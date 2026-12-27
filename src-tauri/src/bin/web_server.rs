//! TELA Studio 无头 WebUI HTTP 服务入口（面向 Linux / 仙宫云 / Docker 容器部署）
//!
//! 同端口提供：
//! - 静态前端 SPA（`<root>/web` 或 `TELA_WEB_DIST`）
//! - `POST /api/invoke/{cmd}`：与桌面端 Tauri IPC 100% 一致的全部业务命令；传 `?async=1` 异步执行防反代 504 超时
//! - `GET /api/tasks/{task_id}`：查询异步长任务执行结果
//! - `GET /api/runtime-state`：页面刷新后立即恢复正在执行的渲染与模型下载状态
//! - `GET /api/events`：SSE 实时事件流（渲染进度、预览帧、模型下载进度、历史/项目变更、异步任务完成通知）
//! - `POST /api/upload`：流式 multipart 文件上传落盘（严禁 base64，导入后自动回收）
//! - `GET /api/download`：成片 MP4 / 工程包 `.mmxpack.zip` 浏览器下载
//! - `GET /media`：同源 HTTP 206 Range 流式媒体播放（无缝穿透云平台 HTTPS 反向代理）
//! - `GET/POST/DELETE /mcp`：同端口挂载标准 MCP Streamable HTTP 端点（动态受 MCP 开关与 Bearer Token 保护）
//! - 可选访问鉴权：设置 `TELA_WEB_PASSWORD`（或 `TELA_WEB_TOKEN`）环境变量即可启用登录密码保护

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path as StdPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, RwLock};
use tokio_util::io::ReaderStream;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use tela_studio_lib::commands::{ops, AppState};
use tela_studio_lib::error::{AppError, AppResult};
use tela_studio_lib::events::{AppEventMessage, AppEventSink};
use tela_studio_lib::history::GenerationHistoryQuery;
use tela_studio_lib::mcp::access::{verify_bearer_token, McpAccessMode};
use tela_studio_lib::mcp::server::{build_cloud_mcp_router, McpService};
use tela_studio_lib::mcp::tasks::McpTaskRegistry;
use tela_studio_lib::mcp::tools::McpContext;
use tela_studio_lib::media::server::LocalMediaServer;
use tela_studio_lib::models::manager::ModelDownloadManager;
use tela_studio_lib::paths::{AppConfig, AppPaths};
use tela_studio_lib::project::types::DirectorProject;
use tela_studio_lib::quick_lab::{QuickImageRequest, QuickVideoRequest};
use tela_studio_lib::tela::client::{RenderController, WorkshopImageRequest};
use tela_studio_lib::tela::supervisor::TelaSupervisor;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebTaskRecord {
    task_id: String,
    cmd: String,
    status: String, // "running" | "succeeded" | "failed"
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<u64>,
}

const WEB_SESSION_TTL_SECS: u64 = 7 * 24 * 3600;

struct WebServerState {
    app: AppState,
    event_tx: broadcast::Sender<AppEventMessage>,
    media_token: String,
    uploads_dir: PathBuf,
    sessions_file: PathBuf,
    web_password: Option<String>,
    /// 持久化会话表：key = sha256(session_token), value = 过期 epoch 秒
    sessions: RwLock<HashMap<String, u64>>,
    tasks: RwLock<HashMap<String, WebTaskRecord>>,
    live_jobs: RwLock<HashMap<String, Value>>,
    downloads: RwLock<HashMap<String, Value>>,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hash_session_token(raw: &str) -> String {
    let mut h = Sha256::new();
    h.update(raw.as_bytes());
    hex::encode(h.finalize())
}

/// 加载或创建持久化媒体访问令牌（重启服务后保持稳定，避免已打开页面的媒体流与浏览器缓存失效）
fn load_or_create_media_token(data_dir: &StdPath) -> String {
    let token_path = data_dir.join("web_media_token");
    if let Ok(raw) = std::fs::read_to_string(&token_path) {
        let trimmed = raw.trim();
        if trimmed.len() >= 20 && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
            return trimmed.to_string();
        }
    }
    let token: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(28)
        .map(char::from)
        .collect();
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&token_path, &token);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600));
    }
    token
}

fn load_persisted_sessions(path: &StdPath) -> HashMap<String, u64> {
    let now = now_epoch_secs();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let mut map: HashMap<String, u64> = serde_json::from_str(&raw).unwrap_or_default();
    map.retain(|_, &mut exp| exp > now);
    map
}

fn save_persisted_sessions(path: &StdPath, sessions: &HashMap<String, u64>) {
    let now = now_epoch_secs();
    let live: HashMap<&String, &u64> = sessions.iter().filter(|(_, &exp)| exp > now).collect();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string(&live) {
        if std::fs::write(&tmp, json).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

async fn is_web_authorized(
    state: &WebServerState,
    headers: &HeaderMap,
    allow_mcp_bearer: bool,
) -> bool {
    let Some(expected_pw) = state.web_password.as_deref() else {
        return true;
    };

    if let Some(sess) = extract_cookie(headers, "tela_session") {
        let hashed = hash_session_token(sess);
        let now = now_epoch_secs();
        if state
            .sessions
            .read()
            .await
            .get(&hashed)
            .copied()
            .map(|exp| exp > now)
            .unwrap_or(false)
        {
            return true;
        }
    }

    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if verify_bearer_token(Some(auth), expected_pw) {
            return true;
        }
        if allow_mcp_bearer {
            let cfg = state.app.config.read().await;
            if cfg.mcp.enabled
                && McpAccessMode::from_str(&cfg.mcp.access_mode) == McpAccessMode::Full
                && verify_bearer_token(Some(auth), &cfg.mcp.token)
            {
                return true;
            }
        }
    }

    false
}

fn unauthorized_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "需要输入访问密码解锁 TELA Studio WebUI",
            "code": "AUTH_REQUIRED"
        })),
    )
        .into_response()
}

#[tokio::main]
async fn main() {
    let paths = AppPaths::discover().expect("failed to initialize TELA Studio paths");
    let uploads_dir = paths.uploads_dir();
    let _ = std::fs::create_dir_all(&uploads_dir);
    let swept = paths.sweep_stale_uploads(Duration::from_secs(24 * 3600));
    if swept > 0 {
        eprintln!("[TELA Studio WebUI] Swept {swept} stale temporary upload file(s)");
    }

    let config = Arc::new(RwLock::new(paths.load_config()));
    let supervisor = Arc::new(TelaSupervisor::new(paths.clone()));
    let downloader = Arc::new(ModelDownloadManager::new());
    let render_ctrl = Arc::new(RenderController::new());

    let (event_tx, _) = broadcast::channel::<AppEventMessage>(512);
    let events = AppEventSink::from_broadcast(event_tx.clone());

    let media_token = load_or_create_media_token(&paths.data_dir);
    let sessions_file = paths.data_dir.join("web_sessions.json");
    let persisted_sessions = load_persisted_sessions(&sessions_file);
    // 同源相对路径 `/media?token=...&path=...`，穿透云端 HTTPS 反代零跨域
    let media_server = LocalMediaServer::from_parts(String::new(), media_token.clone());

    let listen_addr = resolve_listen_addr();
    let listen_port = listen_addr
        .rsplit(':')
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(8188);
    let public_url = std::env::var("TELA_PUBLIC_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mcp_ctx = McpContext {
        app: Some(events.clone()),
        paths: paths.clone(),
        config: config.clone(),
        media_server: Some(media_server.clone()),
        supervisor: supervisor.clone(),
        render_ctrl: render_ctrl.clone(),
        tasks: Arc::new(McpTaskRegistry::new()),
    };
    // 云端同端口挂载 /mcp，无需额外绑定 127.0.0.1:39528
    let mcp_service = Arc::new(McpService::new_embedded(
        mcp_ctx.clone(),
        listen_port,
        public_url,
    ));
    mcp_service.apply_on_startup().await;

    let web_password = std::env::var("TELA_WEB_PASSWORD")
        .or_else(|_| std::env::var("TELA_WEB_TOKEN"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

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
        event_tx: event_tx.clone(),
        media_token: media_token.clone(),
        uploads_dir,
        sessions_file,
        web_password: web_password.clone(),
        sessions: RwLock::new(persisted_sessions),
        tasks: RwLock::new(HashMap::new()),
        live_jobs: RwLock::new(HashMap::new()),
        downloads: RwLock::new(HashMap::new()),
    });

    // 后台追踪实时渲染任务与模型下载进度，供浏览器刷新后立即恢复状态
    spawn_runtime_event_tracker(state.clone());

    let dist_dir = resolve_web_dist_dir(&paths.root_dir);

    let api_router = Router::new()
        .route("/api/health", get(handle_health))
        .route("/api/auth/status", get(handle_auth_status))
        .route("/api/auth/login", post(handle_auth_login))
        .route("/api/auth/logout", post(handle_auth_logout))
        .route("/api/runtime-state", get(handle_runtime_state))
        .route("/api/tasks/{task_id}", get(handle_get_task))
        .route("/api/events", get(handle_events))
        .route("/api/invoke/{cmd}", post(handle_invoke))
        .route(
            "/api/upload",
            post(handle_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/download", get(handle_download))
        .with_state(state.clone());

    let mcp_router = build_cloud_mcp_router(mcp_ctx);
    let media_router = LocalMediaServer::build_router_with_ffmpeg(
        paths.root_dir.clone(),
        paths.ffmpeg_bin.clone(),
        media_token,
    );

    let index_html = dist_dir.join("index.html");
    let static_service = ServeDir::new(&dist_dir).fallback(ServeFile::new(&index_html));

    let router = Router::new()
        .merge(api_router)
        .merge(mcp_router)
        .merge(media_router)
        .fallback_service(static_service);

    let listener = TcpListener::bind(&listen_addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind WebUI server on {listen_addr}: {e}"));

    eprintln!(
        "[TELA Studio WebUI] Listening on http://{listen_addr} | root={} | web={} | auth={} | mcp=/mcp",
        paths.root_dir.display(),
        dist_dir.display(),
        if web_password.is_some() { "enabled" } else { "open" }
    );

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("WebUI server error");

    eprintln!("[TELA Studio WebUI] Shutting down MCP and TELA engine...");
    mcp_service.stop().await;
    supervisor.stop().await;
}

fn spawn_runtime_event_tracker(state: Arc<WebServerState>) {
    let mut rx = state.event_tx.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(msg) => {
                    if msg.event == "tela://job-progress" {
                        if let Some(shot_id) =
                            msg.payload.get("shotId").and_then(|v| v.as_str()).map(str::to_string)
                        {
                            let status = msg
                                .payload
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if status == "cancelled" {
                                state.live_jobs.write().await.remove(&shot_id);
                            } else {
                                state
                                    .live_jobs
                                    .write()
                                    .await
                                    .insert(shot_id.clone(), msg.payload.clone());
                                if status == "completed" {
                                    let st = state.clone();
                                    let sid = shot_id.clone();
                                    tokio::spawn(async move {
                                        tokio::time::sleep(Duration::from_secs(4)).await;
                                        let mut guard = st.live_jobs.write().await;
                                        if guard
                                            .get(&sid)
                                            .and_then(|v| v.get("status"))
                                            .and_then(|v| v.as_str())
                                            == Some("completed")
                                        {
                                            guard.remove(&sid);
                                        }
                                    });
                                }
                            }
                        }
                    } else if msg.event == "tela://download-progress" {
                        if let Some(pack_id) =
                            msg.payload.get("packId").and_then(|v| v.as_str()).map(str::to_string)
                        {
                            let status = msg
                                .payload
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            state
                                .downloads
                                .write()
                                .await
                                .insert(pack_id.clone(), msg.payload.clone());
                            if matches!(status, "completed" | "cancelled" | "failed") {
                                let st = state.clone();
                                let pid = pack_id.clone();
                                let end_status = status.to_string();
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_secs(4)).await;
                                    let mut guard = st.downloads.write().await;
                                    if guard
                                        .get(&pid)
                                        .and_then(|v| v.get("status"))
                                        .and_then(|v| v.as_str())
                                        == Some(end_status.as_str())
                                    {
                                        guard.remove(&pid);
                                    }
                                });
                            }
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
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
    let mcp_enabled = state.app.config.read().await.mcp.enabled;
    Json(json!({
        "status": "ok",
        "service": "tela-studio-web",
        "rootDir": state.app.paths.root_dir.to_string_lossy(),
        "engineRunning": engine.running,
        "engineReady": engine.ready,
        "mcpEnabled": mcp_enabled,
        "authRequired": state.web_password.is_some(),
    }))
}

async fn handle_auth_status(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let auth_required = state.web_password.is_some();
    let authenticated = is_web_authorized(&state, &headers, false).await;
    Json(json!({
        "authRequired": auth_required,
        "authenticated": authenticated
    }))
}

#[derive(Deserialize)]
struct LoginRequest {
    password: String,
}

async fn handle_auth_login(
    State(state): State<Arc<WebServerState>>,
    Json(req): Json<LoginRequest>,
) -> Response {
    let Some(expected) = state.web_password.as_deref() else {
        return (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    };
    if !constant_time_eq(req.password.trim(), expected) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "访问密码不正确" })),
        )
            .into_response();
    }
    let session_token: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(48)
        .map(char::from)
        .collect();
    let exp = now_epoch_secs().saturating_add(WEB_SESSION_TTL_SECS);
    {
        let mut sessions = state.sessions.write().await;
        sessions.insert(hash_session_token(&session_token), exp);
        save_persisted_sessions(&state.sessions_file, &sessions);
    }

    let mut resp = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    if let Ok(cookie) = HeaderValue::from_str(&format!(
        "tela_session={session_token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={WEB_SESSION_TTL_SECS}"
    )) {
        resp.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    resp
}

async fn handle_auth_logout(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
) -> Response {
    if let Some(sess) = extract_cookie(&headers, "tela_session") {
        let mut sessions = state.sessions.write().await;
        if sessions.remove(&hash_session_token(sess)).is_some() {
            save_persisted_sessions(&state.sessions_file, &sessions);
        }
    }
    let mut resp = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("tela_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"),
    );
    resp
}

async fn handle_runtime_state(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
) -> Response {
    if !is_web_authorized(&state, &headers, false).await {
        return unauthorized_response();
    }
    let live_jobs = state.live_jobs.read().await.clone();
    let downloads = state.downloads.read().await.clone();
    let active_tasks: Vec<WebTaskRecord> = state
        .tasks
        .read()
        .await
        .values()
        .filter(|t| t.status == "running")
        .cloned()
        .collect();
    (
        StatusCode::OK,
        Json(json!({
            "liveJobs": live_jobs,
            "downloads": downloads,
            "activeTasks": active_tasks
        })),
    )
        .into_response()
}

async fn handle_get_task(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Response {
    if !is_web_authorized(&state, &headers, false).await {
        return unauthorized_response();
    }
    let guard = state.tasks.read().await;
    match guard.get(&task_id) {
        Some(rec) => (StatusCode::OK, Json(rec)).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "任务不存在或已过期" })),
        )
            .into_response(),
    }
}

async fn handle_events(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
) -> Response {
    if !is_web_authorized(&state, &headers, false).await {
        return unauthorized_response();
    }
    let rx = state.event_tx.subscribe();
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        Box::pin(futures_util::stream::unfold(rx, |mut rx| async move {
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
        }));
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

/// 流式接收浏览器（或 MCP 客户端）上传文件并直接落盘到 `data/uploads/`，返回服务端路径供后续导入命令复用
async fn handle_upload(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !is_web_authorized(&state, &headers, true).await {
        return unauthorized_response();
    }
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

#[derive(Deserialize, Default)]
struct InvokeQuery {
    #[serde(rename = "async", default)]
    async_mode: Option<String>,
}

fn is_async_requested(q: &InvokeQuery, headers: &HeaderMap) -> bool {
    if let Some(v) = q.async_mode.as_deref() {
        if matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes") {
            return true;
        }
    }
    headers
        .get("x-tela-async")
        .and_then(|v| v.to_str().ok())
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

async fn prune_old_tasks(tasks: &RwLock<HashMap<String, WebTaskRecord>>) {
    let now = now_epoch_ms();
    let mut guard = tasks.write().await;
    if guard.len() <= 64 {
        return;
    }
    guard.retain(|_, rec| {
        rec.status == "running"
            || rec
                .finished_at
                .map(|t| now.saturating_sub(t) < 15 * 60 * 1000)
                .unwrap_or(true)
    });
}

async fn handle_invoke(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
    Query(q): Query<InvokeQuery>,
    Path(cmd): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    if !is_web_authorized(&state, &headers, false).await {
        return unauthorized_response();
    }
    let args = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));

    if is_async_requested(&q, &headers) {
        let task_id = format!("wt_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let record = WebTaskRecord {
            task_id: task_id.clone(),
            cmd: cmd.clone(),
            status: "running".to_string(),
            result: None,
            error: None,
            created_at: now_epoch_ms(),
            finished_at: None,
        };
        state.tasks.write().await.insert(task_id.clone(), record);

        let st = state.clone();
        let tid = task_id.clone();
        let cmd_owned = cmd.clone();
        tokio::spawn(async move {
            let outcome = dispatch_command(&st.app, &cmd_owned, args).await;
            let finished_at = now_epoch_ms();
            let done_rec = match outcome {
                Ok(val) => WebTaskRecord {
                    task_id: tid.clone(),
                    cmd: cmd_owned.clone(),
                    status: "succeeded".to_string(),
                    result: Some(val),
                    error: None,
                    created_at: finished_at,
                    finished_at: Some(finished_at),
                },
                Err(err) => WebTaskRecord {
                    task_id: tid.clone(),
                    cmd: cmd_owned.clone(),
                    status: "failed".to_string(),
                    result: None,
                    error: Some(err.to_string()),
                    created_at: finished_at,
                    finished_at: Some(finished_at),
                },
            };
            {
                let mut guard = st.tasks.write().await;
                if let Some(existing) = guard.get_mut(&tid) {
                    existing.status = done_rec.status.clone();
                    existing.result = done_rec.result.clone();
                    existing.error = done_rec.error.clone();
                    existing.finished_at = done_rec.finished_at;
                }
            }
            st.app.events.emit("tela://web-task-done", &done_rec);
            prune_old_tasks(&st.tasks).await;
        });

        return (
            StatusCode::ACCEPTED,
            Json(json!({
                "taskId": task_id,
                "status": "running"
            })),
        )
            .into_response();
    }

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
        "delete_refmod" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                name: String,
            }
            let a: A = parse_args(args)?;
            ops::delete_refmod(state, a.name).await?;
            Ok(Value::Null)
        }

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
        "get_storage_diagnostics" => to_val(ops::get_storage_diagnostics(state).await?),
        "cleanup_temp_caches" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct A {
                stop_engine_first: Option<bool>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::cleanup_temp_caches(state, a.stop_engine_first).await?)
        }
        "browse_server_dir" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct A {
                path: Option<String>,
            }
            let a: A = parse_args(args)?;
            to_val(ops::browse_server_dir(state, a.path).await?)
        }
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
                #[serde(default)]
                prompt: Option<String>,
                #[serde(default)]
                denoise: Option<f64>,
                #[serde(default)]
                options: Option<tela_studio_lib::quick_lab::QuickUpscaleOptions>,
            }
            let a: A = parse_args(args)?;
            to_val(
                ops::quick_upscale_video(
                    state,
                    a.source_path,
                    a.upscaler,
                    a.prompt,
                    a.denoise,
                    a.options,
                )
                .await?,
            )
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
