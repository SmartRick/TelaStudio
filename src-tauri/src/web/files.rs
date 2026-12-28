//! WebUI 文件流式上传落盘（零 base64）与受控目录附件下载接口

use std::path::Path as StdPath;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Multipart, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::web::auth::{is_web_authorized, unauthorized_response};
use crate::web::WebServerState;

/// 流式接收浏览器（或 MCP 客户端）上传文件并直接落盘到 `data/uploads/`，返回服务端路径供后续导入命令复用
pub(super) async fn handle_upload(
    State(state): State<Arc<WebServerState>>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !is_web_authorized(&state, &headers, true).await {
        return unauthorized_response();
    }
    let mut saved_paths: Vec<String> = Vec::new();
    let mut saved_rel_paths: Vec<String> = Vec::new();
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
        if let Some(rel) = state.app.paths.to_rel_path(&dest) {
            saved_rel_paths.push(rel);
        }
    }

    (
        StatusCode::OK,
        Json(json!({ "paths": saved_paths, "relPaths": saved_rel_paths })),
    )
        .into_response()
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
pub(super) struct DownloadQuery {
    token: String,
    path: String,
}

pub(super) async fn handle_download(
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
