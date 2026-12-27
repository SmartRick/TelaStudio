//! TELA Studio 无头 WebUI HTTP 服务入口（面向 Linux / 仙宫云 / Docker 容器部署）
//!
//! 同端口提供：
//! - 静态前端 SPA（`<root>/web` 或 `TELA_WEB_DIST`）
//! - `POST /api/invoke/{cmd}`：与桌面端 Tauri IPC 100% 一致的 65 条业务命令
//! - `GET /api/events`：SSE 实时事件流（渲染进度、预览帧、模型下载进度、历史/项目变更）
//! - `POST /api/upload`：流式 multipart 文件上传落盘（严禁 base64）
//! - `GET /api/download`：成片 MP4 / 工程包 `.mmxpack.zip` 浏览器下载
//! - `GET /media`：同源 HTTP 206 Range 流式媒体播放（无缝穿透云平台 HTTPS 反向代理）

use std::convert::Infallible;
use std::path::{Path as StdPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, RwLock};
use tokio_util::io::ReaderStream;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use tela_studio_lib::commands::{ops, AppState};
use tela_studio_lib::error::{AppError, AppResult};
use tela_studio_lib::events::{AppEventMessage, AppEventSink};
use tela_studio_lib::history::GenerationHistoryQuery;
use tela_studio_lib::mcp::server::McpService;
use tela_studio_lib::mcp::tools::McpContext;
use tela_studio_lib::media::server::LocalMediaServer;
use tela_studio_lib::models::manager::ModelDownloadManager;
use tela_studio_lib::paths::{AppConfig, AppPaths};
use tela_studio_lib::project::types::DirectorProject;
use tela_studio_lib::quick_lab::{QuickImageRequest, QuickVideoRequest};
use tela_studio_lib::tela::client::{RenderController, WorkshopImageRequest};
use tela_studio_lib::tela::supervisor::TelaSupervisor;

struct WebServerState {
    app: AppState,
    event_tx: broadcast::Sender<AppEventMessage>,
    media_token: String,
    uploads_dir: PathBuf,
}

#[tokio::main]
async fn main() {
    let paths = AppPaths::discover().expect("failed to initialize TELA Studio paths");
    let uploads_dir = paths.data_dir.join("uploads");
    let _ = std::fs::create_dir_all(&uploads_dir);

    let config = Arc::new(RwLock::new(paths.load_config()));
    let supervisor = Arc::new(TelaSupervisor::new(paths.clone()));
    let downloader = Arc::new(ModelDownloadManager::new());
    let render_ctrl = Arc::new(RenderController::new());

    let (event_tx, _) = broadcast::channel::<AppEventMessage>(512);
    let events = AppEventSink::from_broadcast(event_tx.clone());

    let media_token: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(28)
        .map(char::from)
        .collect();
    // 同源相对路径 `/media?token=...&path=...`，穿透云端 HTTPS 反代零跨域
    let media_server = LocalMediaServer::from_parts(String::new(), media_token.clone());

    let mcp_ctx = McpContext {
        app: Some(events.clone()),
        paths: paths.clone(),
        config: config.clone(),
        media_server: Some(media_server.clone()),
        supervisor: supervisor.clone(),
        render_ctrl: render_ctrl.clone(),
    };
    let mcp_service = Arc::new(McpService::new(mcp_ctx));
    mcp_service.apply_on_startup().await;

    let app_state = AppState {
        paths: paths.clone(),
        config,
        media_server,
        supervisor: supervisor.clone(),
        downloader,
        render_ctrl,
        mcp_service: mcp_service.clone(),
        events,
    };

    let state = Arc::new(WebServerState {
        app: app_state,
        event_tx,
        media_token: media_token.clone(),
        uploads_dir,
    });

    let dist_dir = resolve_web_dist_dir(&paths.root_dir);
    let listen_addr = resolve_listen_addr();

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let api_router = Router::new()
        .route("/api/health", get(handle_health))
        .route("/api/events", get(handle_events))
        .route("/api/invoke/{cmd}", post(handle_invoke))
        .route(
            "/api/upload",
            post(handle_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/download", get(handle_download))
        .with_state(state.clone());

    let media_router = LocalMediaServer::build_router(paths.root_dir.clone(), media_token);

    let index_html = dist_dir.join("index.html");
    let static_service = ServeDir::new(&dist_dir).not_found_service(ServeFile::new(&index_html));

    let router = Router::new()
        .merge(api_router)
        .merge(media_router)
        .fallback_service(static_service)
        .layer(cors);

    let listener = TcpListener::bind(&listen_addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind WebUI server on {listen_addr}: {e}"));

    eprintln!(
        "[TELA Studio WebUI] Listening on http://{listen_addr} | root={} | web={}",
        paths.root_dir.display(),
        dist_dir.display()
    );

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("WebUI server error");

    eprintln!("[TELA Studio WebUI] Shutting down MCP and TELA engine...");
    mcp_service.stop().await;
    supervisor.stop().await;
}

fn resolve_listen_addr() -> String {
    if let Ok(addr) = std::env::var("TELA_WEB_LISTEN") {
        let t = addr.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    let port = std::env::var("PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(8188);
    format!("0.0.0.0:{port}")
}

fn resolve_web_dist_dir(root_dir: &StdPath) -> PathBuf {
    if let Ok(env_dist) = std::env::var("TELA_WEB_DIST") {
        let p = PathBuf::from(env_dist.trim());
        if p.is_dir() {
            return p;
        }
    }
    let web_dir = root_dir.join("web");
    if web_dir.join("index.html").is_file() {
        return web_dir;
    }
    let dist_dir = root_dir.join("dist");
    if dist_dir.join("index.html").is_file() {
        return dist_dir;
    }
    web_dir
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut sig) = signal(SignalKind::terminate()) {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

async fn handle_health(State(state): State<Arc<WebServerState>>) -> impl IntoResponse {
    let engine = state.app.supervisor.status().await;
    Json(json!({
        "status": "ok",
        "service": "tela-studio-web",
        "rootDir": state.app.paths.root_dir.to_string_lossy(),
        "engineRunning": engine.running,
        "engineReady": engine.ready,
    }))
}

async fn handle_events(
    State(state): State<Arc<WebServerState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.event_tx.subscribe();
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(msg) => {
                    if let Ok(data) = serde_json::to_string(&msg) {
                        return Some((Ok(Event::default().event("tela").data(data)), rx));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

/// 流式接收浏览器上传文件并直接落盘到 `data/uploads/`，返回服务端路径供后续导入命令复用
async fn handle_upload(
    State(state): State<Arc<WebServerState>>,
    mut multipart: Multipart,
) -> Response {
    let mut saved_paths: Vec<String> = Vec::new();
    let _ = tokio::fs::create_dir_all(&state.uploads_dir).await;

    while let Ok(Some(mut field)) = multipart.next_field().await {
        let orig_name = field
            .file_name()
            .map(sanitize_filename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "upload.bin".to_string());
        let uid = &Uuid::new_v4().simple().to_string()[..10];
        let dest = state.uploads_dir.join(format!("{uid}_{orig_name}"));

        let mut file = match File::create(&dest).await {
            Ok(f) => f,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("创建上传临时文件失败: {e}") })),
                )
                    .into_response();
            }
        };

        while let Ok(Some(chunk)) = field.chunk().await {
            if let Err(e) = file.write_all(&chunk).await {
                let _ = tokio::fs::remove_file(&dest).await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("写入上传文件失败: {e}") })),
                )
                    .into_response();
            }
        }
        if let Err(e) = file.flush().await {
            let _ = tokio::fs::remove_file(&dest).await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("刷新上传文件失败: {e}") })),
            )
                .into_response();
        }
        saved_paths.push(dest.to_string_lossy().to_string());
    }

    (StatusCode::OK, Json(json!({ "paths": saved_paths }))).into_response()
}

fn sanitize_filename(raw: &str) -> String {
    let base = StdPath::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') || !c.is_ascii() {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    cleaned.trim_matches('.').to_string()
}

#[derive(Deserialize)]
struct DownloadQuery {
    token: String,
    path: String,
}

async fn handle_download(
    State(state): State<Arc<WebServerState>>,
    Query(q): Query<DownloadQuery>,
) -> Response {
    if q.token != state.media_token {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }

    let raw = q.path.trim();
    if raw.is_empty() {
        return (StatusCode::BAD_REQUEST, "missing path").into_response();
    }

    // 同时支持相对路径（projects/...、outputs/...）与根目录下绝对路径（导出命令返回的路径）
    let candidate = StdPath::new(raw);
    let full_path = if candidate.is_absolute() {
        match (
            candidate.canonicalize(),
            state.app.paths.root_dir.canonicalize(),
        ) {
            (Ok(canon), Ok(root_canon)) if canon.starts_with(&root_canon) => {
                let rel = canon
                    .strip_prefix(&root_canon)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if !rel.starts_with("outputs/") && !rel.starts_with("projects/") {
                    return (StatusCode::FORBIDDEN, "forbidden path").into_response();
                }
                canon
            }
            _ => return (StatusCode::FORBIDDEN, "forbidden path").into_response(),
        }
    } else {
        let norm = raw.replace('\\', "/");
        if (!norm.starts_with("outputs/") && !norm.starts_with("projects/"))
            || norm.contains("..")
            || norm.contains(':')
        {
            return (StatusCode::FORBIDDEN, "forbidden path").into_response();
        }
        state.app.paths.root_dir.join(&norm)
    };

    let file = match File::open(&full_path).await {
        Ok(f) => f,
        Err(_) => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    let meta = match file.metadata().await {
        Ok(m) if m.is_file() => m,
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };

    let fname = full_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("download.bin");
    let mime = mime_guess::from_path(&full_path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();

    let stream = ReaderStream::new(file);
    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = StatusCode::OK;
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&meta.len().to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    let encoded_name = urlencoding::encode(fname);
    if let Ok(v) = HeaderValue::from_str(&format!(
        "attachment; filename=\"download\"; filename*=UTF-8''{encoded_name}"
    )) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    resp
}

async fn handle_invoke(
    State(state): State<Arc<WebServerState>>,
    Path(cmd): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    let args = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    match dispatch_command(&state.app, &cmd, args).await {
        Ok(val) => (StatusCode::OK, Json(val)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

fn parse_args<T: serde::de::DeserializeOwned>(args: Value) -> AppResult<T> {
    serde_json::from_value(args).map_err(|e| AppError::msg(format!("参数解析失败: {e}")))
}

fn to_val<T: serde::Serialize>(v: T) -> AppResult<Value> {
    serde_json::to_value(v).map_err(AppError::from)
}

async fn dispatch_command(state: &AppState, cmd: &str, args: Value) -> AppResult<Value> {
    match cmd {
        "get_bootstrap_info" => to_val(ops::get_bootstrap_info(state).await?),
        "run_doctor" => to_val(ops::run_doctor(state).await?),
        "get_config" => to_val(ops::get_config(state).await?),
        "save_config" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                config: AppConfig,
            }
            let a: A = parse_args(args)?;
            to_val(ops::save_config(state, a.config).await?)
        }

        "mcp_get_status" => to_val(ops::mcp_get_status(state).await?),
        "mcp_set_enabled" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                enabled: bool,
            }
            let a: A = parse_args(args)?;
            to_val(ops::mcp_set_enabled(state, a.enabled).await?)
        }
        "mcp_set_port" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                port: u16,
            }
            let a: A = parse_args(args)?;
            to_val(ops::mcp_set_port(state, a.port).await?)
        }
        "mcp_set_access_mode" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                access_mode: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::mcp_set_access_mode(state, a.access_mode).await?)
        }
        "mcp_regenerate_token" => to_val(ops::mcp_regenerate_token(state).await?),

        "engine_start" => to_val(ops::engine_start(state).await?),
        "engine_restart" => to_val(ops::engine_restart(state).await?),
        "engine_stop" => to_val(ops::engine_stop(state).await?),
        "engine_status" => to_val(ops::engine_status(state).await?),
        "engine_free_vram" => to_val(ops::engine_free_vram(state).await?),

        "list_projects" => to_val(ops::list_projects(state).await?),
        "get_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::get_project(state, a.project_id).await?)
        }
        "create_project" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct A {
                title: Option<String>,
                template: Option<String>,
                aspect_ratio: Option<String>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::create_project(state, a.title, a.template, a.aspect_ratio).await?)
        }
        "rename_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                title: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::rename_project(state, a.project_id, a.title).await?)
        }
        "duplicate_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::duplicate_project(state, a.project_id).await?)
        }
        "open_project_folder" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
            }
            let a: A = parse_args(args)?;
            ops::open_project_folder(state, a.project_id).await?;
            Ok(Value::Null)
        }
        "save_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project: DirectorProject,
            }
            let a: A = parse_args(args)?;
            to_val(ops::save_project(state, a.project).await?)
        }
        "delete_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
            }
            let a: A = parse_args(args)?;
            ops::delete_project(state, a.project_id).await?;
            Ok(Value::Null)
        }

        "import_project_media" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                source_path: String,
                kind: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::import_project_media(state, a.project_id, a.source_path, a.kind).await?)
        }
        "import_project_media_from_rel" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                source_rel_path: String,
                kind: String,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::import_project_media_from_rel(state, a.project_id, a.source_rel_path, a.kind)
                    .await?,
            )
        }
        "probe_project_audio" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                rel_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::probe_project_audio(state, a.rel_path).await?)
        }
        "import_source_clip" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                source_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::import_source_clip(state, a.project_id, a.source_path).await?)
        }
        "import_source_clip_from_rel" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                source_rel_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::import_source_clip_from_rel(state, a.project_id, a.source_rel_path).await?)
        }
        "list_history_assets" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct A {
                limit: Option<usize>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::list_history_assets(state, a.limit).await?)
        }
        "save_shot_mask_png" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                png_bytes: Vec<u8>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::save_shot_mask_png(state, a.project_id, a.png_bytes).await?)
        }
        "remove_project_file" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                rel_path: String,
            }
            let a: A = parse_args(args)?;
            ops::remove_project_file(state, a.project_id, a.rel_path).await?;
            Ok(Value::Null)
        }
        "delete_shot_take" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                shot_id: String,
                take_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::delete_shot_take(state, a.project_id, a.shot_id, a.take_id).await?)
        }

        "capture_video_frame" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                video_rel_path: String,
                time_sec: f64,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::capture_video_frame(state, a.project_id, a.video_rel_path, a.time_sec).await?,
            )
        }
        "extract_video_audio" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                video_rel_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::extract_video_audio(state, a.project_id, a.video_rel_path).await?)
        }
        "detect_video_scenes" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                video_rel_path: String,
                threshold: Option<f64>,
                min_scene_sec: Option<f64>,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::detect_video_scenes(state, a.video_rel_path, a.threshold, a.min_scene_sec)
                    .await?,
            )
        }

        "export_project_movie" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                out_path: Option<String>,
                scale_mode: Option<String>,
                mute_audio: Option<bool>,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::export_project_movie(
                    state,
                    a.project_id,
                    a.out_path,
                    a.scale_mode,
                    a.mute_audio,
                )
                .await?,
            )
        }
        "export_project_pack" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                #[serde(default)]
                out_zip_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::export_project_pack(state, a.project_id, a.out_zip_path).await?)
        }
        "import_project_pack" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                zip_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::import_project_pack(state, a.zip_path).await?)
        }

        "run_director_shot" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                shot_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::run_director_shot(state, a.project_id, a.shot_id).await?)
        }
        "run_director_batch" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                shot_ids: Vec<String>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::run_director_batch(state, a.project_id, a.shot_ids).await?)
        }
        "cancel_render_jobs" => {
            ops::cancel_render_jobs(state).await?;
            Ok(Value::Null)
        }
        "upscale_shot_take" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                project_id: String,
                shot_id: String,
                take_id: String,
                upscaler: String,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::upscale_shot_take(state, a.project_id, a.shot_id, a.take_id, a.upscaler)
                    .await?,
            )
        }
        "generate_workshop_image" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                request: WorkshopImageRequest,
            }
            let a: A = parse_args(args)?;
            to_val(ops::generate_workshop_image(state, a.request).await?)
        }

        "create_refmod" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                name: String,
                ref_rel_paths: Vec<String>,
                description: Option<String>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::create_refmod(state, a.name, a.ref_rel_paths, a.description).await?)
        }
        "list_refmods" => to_val(ops::list_refmods(state).await?),

        "list_model_packs" => to_val(ops::list_model_packs(state).await?),
        "download_model_pack" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                pack_id: String,
            }
            let a: A = parse_args(args)?;
            ops::download_model_pack(state, a.pack_id).await?;
            Ok(Value::Null)
        }
        "download_model_file" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                pack_id: String,
                file_id: String,
            }
            let a: A = parse_args(args)?;
            ops::download_model_file(state, a.pack_id, a.file_id).await?;
            Ok(Value::Null)
        }
        "cancel_model_download" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                pack_id: String,
            }
            let a: A = parse_args(args)?;
            ops::cancel_model_download(state, a.pack_id).await?;
            Ok(Value::Null)
        }
        "delete_model_file" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                dest_rel: String,
            }
            let a: A = parse_args(args)?;
            ops::delete_model_file(state, a.dest_rel).await?;
            Ok(Value::Null)
        }
        "get_models_storage_summary" => to_val(ops::get_models_storage_summary(state).await?),
        "read_license_notices" => to_val(ops::read_license_notices(state).await?),

        "open_path_in_os" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                path: String,
            }
            let a: A = parse_args(args)?;
            ops::open_path_in_os(a.path).await?;
            Ok(Value::Null)
        }
        "reveal_path_in_os" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                path: String,
            }
            let a: A = parse_args(args)?;
            ops::reveal_path_in_os(a.path).await?;
            Ok(Value::Null)
        }
        "reveal_project_file" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                rel_path: String,
            }
            let a: A = parse_args(args)?;
            ops::reveal_project_file(state, a.rel_path).await?;
            Ok(Value::Null)
        }

        "list_quick_outputs" => to_val(ops::list_quick_outputs(state).await?),
        "delete_quick_output" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                item_id: String,
            }
            let a: A = parse_args(args)?;
            ops::delete_quick_output(state, a.item_id).await?;
            Ok(Value::Null)
        }
        "stage_quick_input" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                source_path: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::stage_quick_input(state, a.source_path).await?)
        }
        "quick_run_video" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                request: QuickVideoRequest,
            }
            let a: A = parse_args(args)?;
            to_val(ops::quick_run_video(state, a.request).await?)
        }
        "quick_run_image" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                request: QuickImageRequest,
            }
            let a: A = parse_args(args)?;
            to_val(ops::quick_run_image(state, a.request).await?)
        }
        "quick_upscale_video" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                source_path: String,
                upscaler: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::quick_upscale_video(state, a.source_path, a.upscaler).await?)
        }
        "promote_quick_to_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                item_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::promote_quick_to_project(state, a.item_id).await?)
        }

        "list_generation_history" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct A {
                query: Option<GenerationHistoryQuery>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::list_generation_history(state, a.query).await?)
        }
        "get_generation_record" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                record_id: String,
            }
            let a: A = parse_args(args)?;
            to_val(ops::get_generation_record(state, a.record_id).await?)
        }
        "delete_generation_record" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                record_id: String,
                delete_file: Option<bool>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::delete_generation_record(state, a.record_id, a.delete_file).await?)
        }
        "clear_failed_generation_records" => {
            to_val(ops::clear_failed_generation_records(state).await?)
        }

        other => Err(AppError::msg(format!("未知 WebUI 命令: {other}"))),
    }
}
