//! TELA Studio 标准 MCP Streamable HTTP 服务端（Axum + 无状态 JSON-RPC 2.0）。
//!
//! 设计参考像素图图（PixLab）MCP 架构：
//! - 仅绑定本机回环 `127.0.0.1:<port>/mcp`（默认端口 `39528`，避开 Windows 保留段与像素图图 39527）
//! - 动态读取 Bearer 令牌与访问权限模式（重置令牌/切换只读模式立即生效，无需重启）
//! - Origin 回环校验防 CSRF；完整兼容 `2025-06-18` / `2025-03-26` / `2024-11-05` 协议版本
//! - 支持 `initialize` / `ping` / `tools/list` / `tools/call` / `resources/list` / `resources/templates/list` / `resources/read` / `prompts/list` / `prompts/get`
//! - 支持单条与批量 JSON-RPC 请求、GET 服务发现信息与优雅启停。

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use futures_util::stream;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};

use crate::error::{AppError, AppResult};
use crate::history;
use crate::paths::{McpConfig, MCP_DEFAULT_PORT};
use crate::project::store;

use super::access::{
    generate_mcp_token, is_allowed_cloud_origin, is_allowed_loopback_origin, verify_bearer_token,
    McpAccessMode,
};
use super::guides::{
    get_mcp_prompt, list_mcp_prompts, list_mcp_resource_templates, list_mcp_resources,
    DIRECTOR_GUIDE_MARKDOWN, H3_PROMPT_GUIDE_MARKDOWN, MCP_DEFAULT_PROTOCOL, MCP_INSTRUCTIONS,
    MCP_SERVER_NAME, MCP_SERVER_VERSION, MCP_SUPPORTED_PROTOCOLS,
};
use super::tools::{
    count_tools, dispatch_tool, is_long_running_tool, list_visible_tools_json,
    summarize_project_for_agent, McpContext,
};

const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub token: String,
    pub url: String,
    pub access_mode: String,
    pub error: String,
    pub tool_count: usize,
    pub visible_tool_count: usize,
    /// "local"（桌面独立回环端口） | "cloud_embedded"（云端 WebUI 同端口挂载 /mcp）
    pub transport_mode: String,
}

struct RunningHandle {
    port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

struct EmbeddedConfig {
    port: u16,
    public_base_url: Option<String>,
}

pub struct McpService {
    ctx: McpContext,
    runtime: Mutex<Option<RunningHandle>>,
    last_error: Mutex<String>,
    embedded: Option<EmbeddedConfig>,
}

impl McpService {
    pub fn new(ctx: McpContext) -> Self {
        Self {
            ctx,
            runtime: Mutex::new(None),
            last_error: Mutex::new(String::new()),
            embedded: None,
        }
    }

    /// 云端 WebUI 同端口挂载模式：复用 WebUI 主监听端口的 `/mcp` 路由，无需另开回环端口
    pub fn new_embedded(ctx: McpContext, port: u16, public_base_url: Option<String>) -> Self {
        let cleaned = public_base_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        Self {
            ctx,
            runtime: Mutex::new(None),
            last_error: Mutex::new(String::new()),
            embedded: Some(EmbeddedConfig {
                port,
                public_base_url: cleaned,
            }),
        }
    }

    /// 确保配置中始终存在有效令牌与合法端口
    pub async fn ensure_config(&self) -> AppResult<McpConfig> {
        let mut cfg = self.ctx.config.write().await;
        let mut dirty = false;
        if cfg.mcp.token.trim().is_empty() {
            cfg.mcp.token = generate_mcp_token();
            dirty = true;
        }
        if cfg.mcp.port < 1024 {
            cfg.mcp.port = MCP_DEFAULT_PORT;
            dirty = true;
        }
        let norm_mode = McpAccessMode::from_str(&cfg.mcp.access_mode).as_str().to_string();
        if cfg.mcp.access_mode != norm_mode {
            cfg.mcp.access_mode = norm_mode;
            dirty = true;
        }
        if dirty {
            self.ctx.paths.save_config(&cfg)?;
        }
        Ok(cfg.mcp.clone())
    }

    pub async fn apply_on_startup(&self) {
        if let Ok(mcp_cfg) = self.ensure_config().await {
            if mcp_cfg.enabled {
                let _ = self.start().await;
            }
        }
    }

    pub async fn start(&self) -> AppResult<McpStatus> {
        let mcp_cfg = self.ensure_config().await?;
        if self.embedded.is_some() {
            *self.last_error.lock().await = String::new();
            return Ok(self.status().await);
        }
        {
            let guard = self.runtime.lock().await;
            if let Some(h) = guard.as_ref() {
                if h.port == mcp_cfg.port && !h.join.is_finished() {
                    return Ok(self.status().await);
                }
            }
        }
        self.stop().await;

        let addr = format!("127.0.0.1:{}", mcp_cfg.port);
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => l,
            Err(err) => {
                let msg = format!("MCP 服务端口 {} 启动失败: {err}", mcp_cfg.port);
                *self.last_error.lock().await = msg.clone();
                return Err(AppError::msg(msg));
            }
        };

        let bound_port = listener.local_addr()?.port();
        let (tx, rx) = oneshot::channel::<()>();
        let router = build_mcp_router(self.ctx.clone());

        let join = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        *self.last_error.lock().await = String::new();
        *self.runtime.lock().await = Some(RunningHandle {
            port: bound_port,
            shutdown_tx: Some(tx),
            join,
        });

        Ok(self.status().await)
    }

    pub async fn stop(&self) {
        let mut guard = self.runtime.lock().await;
        if let Some(mut handle) = guard.take() {
            if let Some(tx) = handle.shutdown_tx.take() {
                let _ = tx.send(());
            }
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle.join).await;
        }
    }

    pub async fn set_enabled(&self, enabled: bool) -> AppResult<McpStatus> {
        let _ = self.ensure_config().await?;
        {
            let mut cfg = self.ctx.config.write().await;
            cfg.mcp.enabled = enabled;
            self.ctx.paths.save_config(&cfg)?;
        }
        if enabled {
            self.start().await
        } else {
            self.stop().await;
            *self.last_error.lock().await = String::new();
            Ok(self.status().await)
        }
    }

    pub async fn set_port(&self, port: u16) -> AppResult<McpStatus> {
        if port < 1024 {
            return Err(AppError::msg("端口需在 1024-65535 之间"));
        }
        if self.embedded.is_some() {
            return Ok(self.status().await);
        }
        let was_enabled = {
            let mut cfg = self.ctx.config.write().await;
            cfg.mcp.port = port;
            self.ctx.paths.save_config(&cfg)?;
            cfg.mcp.enabled
        };
        let is_running = self.runtime.lock().await.is_some();
        if was_enabled || is_running {
            self.stop().await;
            self.start().await
        } else {
            Ok(self.status().await)
        }
    }

    pub async fn set_access_mode(&self, mode: &str) -> AppResult<McpStatus> {
        let norm = McpAccessMode::from_str(mode).as_str().to_string();
        {
            let mut cfg = self.ctx.config.write().await;
            cfg.mcp.access_mode = norm;
            self.ctx.paths.save_config(&cfg)?;
        }
        Ok(self.status().await)
    }

    pub async fn regenerate_token(&self) -> AppResult<McpStatus> {
        {
            let mut cfg = self.ctx.config.write().await;
            cfg.mcp.token = generate_mcp_token();
            self.ctx.paths.save_config(&cfg)?;
        }
        Ok(self.status().await)
    }

    pub async fn status(&self) -> McpStatus {
        let mcp_cfg = self.ensure_config().await.unwrap_or_default();
        let mode = McpAccessMode::from_str(&mcp_cfg.access_mode);
        let (tool_count, visible_tool_count) = count_tools(mode);
        let error = self.last_error.lock().await.clone();

        if let Some(emb) = &self.embedded {
            let url = match &emb.public_base_url {
                Some(base) => format!("{base}/mcp"),
                None => "/mcp".to_string(),
            };
            return McpStatus {
                enabled: mcp_cfg.enabled,
                running: mcp_cfg.enabled,
                host: "0.0.0.0".to_string(),
                port: emb.port,
                token: mcp_cfg.token,
                url,
                access_mode: mode.as_str().to_string(),
                error,
                tool_count,
                visible_tool_count,
                transport_mode: "cloud_embedded".to_string(),
            };
        }

        let (running, active_port) = {
            let guard = self.runtime.lock().await;
            match guard.as_ref() {
                Some(h) if !h.join.is_finished() => (true, h.port),
                _ => (false, mcp_cfg.port),
            }
        };

        McpStatus {
            enabled: mcp_cfg.enabled,
            running,
            host: "127.0.0.1".to_string(),
            port: active_port,
            token: mcp_cfg.token,
            url: format!("http://127.0.0.1:{active_port}/mcp"),
            access_mode: mode.as_str().to_string(),
            error,
            tool_count,
            visible_tool_count,
            transport_mode: "local".to_string(),
        }
    }
}

pub fn build_mcp_router(ctx: McpContext) -> Router {
    Router::new()
        .route("/mcp", any(handle_mcp_http))
        .fallback(handle_not_found)
        .with_state(Arc::new(ctx))
}

/// 云端 WebUI 主端口直接挂载的 `/mcp` 路由（受 `cfg.mcp.enabled` 动态开关与 Bearer Token 保护）
pub fn build_cloud_mcp_router(ctx: McpContext) -> Router {
    Router::new()
        .route("/mcp", any(handle_cloud_mcp_http))
        .with_state(Arc::new(ctx))
}

async fn handle_not_found() -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        &jsonrpc_err(Value::Null, -32601, "Not Found (use /mcp)"),
        None,
        MCP_DEFAULT_PROTOCOL,
    )
}

async fn handle_mcp_http(
    State(ctx): State<Arc<McpContext>>,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_mcp_http_inner(ctx, method, headers, body, false).await
}

pub async fn handle_cloud_mcp_http(
    State(ctx): State<Arc<McpContext>>,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_mcp_http_inner(ctx, method, headers, body, true).await
}

async fn handle_mcp_http_inner(
    ctx: Arc<McpContext>,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Bytes,
    cloud_mode: bool,
) -> Response {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let origin_ok = if cloud_mode {
        let req_host = headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(header::HOST))
            .and_then(|v| v.to_str().ok());
        is_allowed_cloud_origin(origin.as_deref(), req_host)
    } else {
        is_allowed_loopback_origin(origin.as_deref())
    };

    if !origin_ok {
        return json_response(
            StatusCode::FORBIDDEN,
            &jsonrpc_err(Value::Null, -32000, "Forbidden Origin"),
            None,
            MCP_DEFAULT_PROTOCOL,
        );
    }

    if method == axum::http::Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        apply_cors_headers(resp.headers_mut(), origin.as_deref(), MCP_DEFAULT_PROTOCOL);
        return resp;
    }

    let (enabled, expected_token, access_mode) = {
        let cfg = ctx.config.read().await;
        (
            cfg.mcp.enabled,
            cfg.mcp.token.clone(),
            McpAccessMode::from_str(&cfg.mcp.access_mode),
        )
    };

    if cloud_mode && !enabled {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &jsonrpc_err(
                Value::Null,
                -32000,
                "MCP 服务当前未开启：请在 TELA Studio「系统设置 → MCP 服务」打开开关",
            ),
            origin.as_deref(),
            MCP_DEFAULT_PROTOCOL,
        );
    }

    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if !verify_bearer_token(auth_header, &expected_token) {
        return json_response(
            StatusCode::UNAUTHORIZED,
            &jsonrpc_err(
                Value::Null,
                -32000,
                "无效令牌：请在 TELA Studio「系统设置 → MCP 服务」中复制正确令牌",
            ),
            origin.as_deref(),
            MCP_DEFAULT_PROTOCOL,
        );
    }

    let req_proto = headers
        .get("mcp-protocol-version")
        .and_then(|v| v.to_str().ok())
        .filter(|v| MCP_SUPPORTED_PROTOCOLS.contains(v))
        .unwrap_or(MCP_DEFAULT_PROTOCOL);

    if method == axum::http::Method::GET {
        let (total, visible) = count_tools(access_mode);
        let discovery = json!({
            "name": MCP_SERVER_NAME,
            "version": MCP_SERVER_VERSION,
            "protocolVersion": req_proto,
            "transport": "streamable-http",
            "endpoint": "/mcp",
            "accessMode": access_mode.as_str(),
            "toolCount": total,
            "visibleToolCount": visible,
            "tools": list_visible_tools_json(access_mode),
        });
        return json_response(StatusCode::OK, &discovery, origin.as_deref(), req_proto);
    }

    if method == axum::http::Method::DELETE {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        apply_cors_headers(resp.headers_mut(), origin.as_deref(), req_proto);
        return resp;
    }

    if method != axum::http::Method::POST {
        return json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            &jsonrpc_err(Value::Null, -32600, "Method Not Allowed"),
            origin.as_deref(),
            req_proto,
        );
    }

    if body.len() > MAX_BODY_BYTES {
        return json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            &jsonrpc_err(Value::Null, -32600, "Request body exceeds 4MB limit"),
            origin.as_deref(),
            req_proto,
        );
    }

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &jsonrpc_err(Value::Null, -32700, &format!("Parse error: {err}")),
                origin.as_deref(),
                req_proto,
            );
        }
    };

    if let Some(batch) = parsed.as_array() {
        if batch.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                &jsonrpc_err(Value::Null, -32600, "Invalid Request: empty JSON-RPC batch"),
                origin.as_deref(),
                req_proto,
            );
        }
        let mut out_list = Vec::new();
        let mut negotiated_proto = req_proto.to_string();
        for item in batch {
            if let Some((resp_val, proto_opt)) =
                handle_jsonrpc_message(&ctx, access_mode, item).await
            {
                if let Some(p) = proto_opt {
                    negotiated_proto = p;
                }
                out_list.push(resp_val);
            }
        }
        if out_list.is_empty() {
            let mut resp = StatusCode::ACCEPTED.into_response();
            apply_cors_headers(resp.headers_mut(), origin.as_deref(), &negotiated_proto);
            return resp;
        }
        return json_response(
            StatusCode::OK,
            &Value::Array(out_list),
            origin.as_deref(),
            &negotiated_proto,
        );
    }

    // 云端防反代 504 保活：若客户端声明接受 text/event-stream 且同步调用耗时 GPU/FFmpeg 工具，
    // 按 MCP Streamable HTTP 规范返回 SSE 流并每 15s 发送 keepalive 注释帧，执行完毕后推送最终 JSON-RPC 响应。
    let accepts_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(false);
    let is_sync_long_tool_call = parsed
        .as_object()
        .filter(|obj| obj.get("method").and_then(|v| v.as_str()) == Some("tools/call"))
        .and_then(|obj| obj.get("params"))
        .and_then(|p| p.as_object())
        .map(|p| {
            let name = p
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let wants_async = p
                .get("arguments")
                .and_then(|a| a.get("async"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            !wants_async && is_long_running_tool(name)
        })
        .unwrap_or(false);

    if accepts_sse && is_sync_long_tool_call {
        let ctx_sse = ctx.clone();
        let msg_sse = parsed;
        let stream = stream::once(async move {
            let payload = match handle_jsonrpc_message(&ctx_sse, access_mode, &msg_sse).await {
                Some((resp_val, _)) => {
                    serde_json::to_string(&resp_val).unwrap_or_else(|_| "{}".to_string())
                }
                None => "{}".to_string(),
            };
            Ok::<Event, Infallible>(Event::default().event("message").data(payload))
        });
        let sse = Sse::new(stream).keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keepalive"),
        );
        let mut resp = sse.into_response();
        apply_cors_headers(resp.headers_mut(), origin.as_deref(), req_proto);
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        );
        resp.headers_mut()
            .insert("x-accel-buffering", HeaderValue::from_static("no"));
        return resp;
    }

    match handle_jsonrpc_message(&ctx, access_mode, &parsed).await {
        Some((resp_val, proto_opt)) => {
            let proto = proto_opt.as_deref().unwrap_or(req_proto);
            json_response(StatusCode::OK, &resp_val, origin.as_deref(), proto)
        }
        None => {
            let mut resp = StatusCode::ACCEPTED.into_response();
            apply_cors_headers(resp.headers_mut(), origin.as_deref(), req_proto);
            resp
        }
    }
}

async fn handle_jsonrpc_message(
    ctx: &McpContext,
    mode: McpAccessMode,
    msg: &Value,
) -> Option<(Value, Option<String>)> {
    let Some(obj) = msg.as_object() else {
        return Some((jsonrpc_err(Value::Null, -32600, "Invalid JSON-RPC Request"), None));
    };
    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Some((jsonrpc_err(Value::Null, -32600, "Invalid JSON-RPC version"), None));
    }
    let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
        return Some((jsonrpc_err(Value::Null, -32600, "Missing method"), None));
    };

    let req_id = obj.get("id").cloned();
    let is_notification = req_id.is_none() || req_id.as_ref() == Some(&Value::Null);
    let id_val = req_id.unwrap_or(Value::Null);
    let params = obj
        .get("params")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let client_proto = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or(MCP_DEFAULT_PROTOCOL);
            let chosen = if MCP_SUPPORTED_PROTOCOLS.contains(&client_proto) {
                client_proto
            } else {
                MCP_DEFAULT_PROTOCOL
            };
            let result = json!({
                "protocolVersion": chosen,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": {
                    "name": MCP_SERVER_NAME,
                    "version": MCP_SERVER_VERSION
                },
                "instructions": MCP_INSTRUCTIONS
            });
            Some((jsonrpc_ok(id_val, result), Some(chosen.to_string())))
        }
        "notifications/initialized" | "notifications/cancelled" => None,
        "ping" => {
            if is_notification {
                None
            } else {
                Some((jsonrpc_ok(id_val, json!({})), None))
            }
        }
        "tools/list" => Some((
            jsonrpc_ok(id_val, json!({ "tools": list_visible_tools_json(mode) })),
            None,
        )),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let tool_args = params
                .get("arguments")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));

            match dispatch_tool(ctx, mode, name, &tool_args).await {
                Ok(out) => {
                    let pretty = serde_json::to_string_pretty(&out.data)
                        .unwrap_or_else(|_| out.data.to_string());
                    let mut content = vec![json!({ "type": "text", "text": pretty })];
                    for (mime, b64) in out.images {
                        content.push(json!({
                            "type": "image",
                            "mimeType": mime,
                            "data": b64
                        }));
                    }
                    Some((
                        jsonrpc_ok(
                            id_val,
                            json!({
                                "content": content,
                                "structuredContent": out.data,
                                "isError": false
                            }),
                        ),
                        None,
                    ))
                }
                Err(err_msg) => Some((
                    jsonrpc_ok(
                        id_val,
                        json!({
                            "content": [{ "type": "text", "text": format!("工具执行失败 ({name}): {err_msg}") }],
                            "isError": true
                        }),
                    ),
                    None,
                )),
            }
        }
        "resources/list" => Some((jsonrpc_ok(id_val, list_mcp_resources()), None)),
        "resources/templates/list" => {
            Some((jsonrpc_ok(id_val, list_mcp_resource_templates()), None))
        }
        "resources/read" => {
            let uri = params
                .get("uri")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match read_mcp_resource(ctx, mode, uri).await {
                Ok(res) => Some((jsonrpc_ok(id_val, res), None)),
                Err(msg) => Some((jsonrpc_err(id_val, -32602, &msg), None)),
            }
        }
        "prompts/list" => Some((jsonrpc_ok(id_val, list_mcp_prompts()), None)),
        "prompts/get" => {
            let pname = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let pargs = params
                .get("arguments")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            match get_mcp_prompt(pname, &pargs) {
                Ok(res) => Some((jsonrpc_ok(id_val, res), None)),
                Err(msg) => Some((jsonrpc_err(id_val, -32602, &msg), None)),
            }
        }
        other => {
            if is_notification {
                None
            } else {
                Some((
                    jsonrpc_err(id_val, -32601, &format!("Method not found: {other}")),
                    None,
                ))
            }
        }
    }
}

async fn read_mcp_resource(
    ctx: &McpContext,
    mode: McpAccessMode,
    uri: &str,
) -> Result<Value, String> {
    if uri == "tela://director/guide" {
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": DIRECTOR_GUIDE_MARKDOWN
            }]
        }));
    }
    if uri == "tela://director/prompt-guide" {
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": H3_PROMPT_GUIDE_MARKDOWN
            }]
        }));
    }
    if uri == "tela://system/status" {
        let out = dispatch_tool(ctx, mode, "tela_get_system_status", &json!({})).await?;
        let txt = serde_json::to_string_pretty(&out.data).unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    if uri == "tela://models/packs" {
        let out = dispatch_tool(ctx, mode, "tela_list_model_packs", &json!({})).await?;
        let txt = serde_json::to_string_pretty(&out.data).unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    if uri == "tela://history/recent" {
        let page = history::list_history(
            &ctx.paths,
            Some(history::GenerationHistoryQuery {
                limit: Some(30),
                ..Default::default()
            }),
        )
        .map_err(|e| e.to_string())?;
        let txt = serde_json::to_string_pretty(&page).unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    if let Some(rid) = uri.strip_prefix("tela://history/") {
        let clean = rid.trim_matches('/');
        let rec = history::get_record(&ctx.paths, clean).map_err(|e| e.to_string())?;
        let txt = serde_json::to_string_pretty(&rec).unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    if uri == "tela://director/projects" {
        let items = store::list_projects(&ctx.paths).map_err(|e| e.to_string())?;
        let txt = serde_json::to_string_pretty(&json!({ "count": items.len(), "projects": items }))
            .unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    if let Some(pid) = uri.strip_prefix("tela://director/projects/") {
        let clean = pid.trim_matches('/');
        let proj = store::get_project(&ctx.paths, clean).map_err(|e| e.to_string())?;
        let summary = summarize_project_for_agent(&ctx.paths, &proj, false, false);
        let txt = serde_json::to_string_pretty(&summary).unwrap_or_default();
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": txt
            }]
        }));
    }
    Err(format!("未知 MCP 资源 URI: {uri}"))
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn jsonrpc_err(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: Option<&str>, protocol: &str) {
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "Content-Type, Accept, Authorization, Mcp-Session-Id, MCP-Protocol-Version",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Mcp-Session-Id, MCP-Protocol-Version"),
    );
    if let Ok(v) = HeaderValue::from_str(protocol) {
        headers.insert("mcp-protocol-version", v);
    }
    if let Some(orig) = origin {
        if let Ok(v) = HeaderValue::from_str(orig) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
            headers.insert(header::VARY, HeaderValue::from_static("Origin"));
        }
    }
}

fn json_response(status: StatusCode, body: &Value, origin: Option<&str>, protocol: &str) -> Response {
    let payload = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = Response::new(axum::body::Body::from(payload));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    apply_cors_headers(h, origin, protocol);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tasks::McpTaskRegistry;
    use crate::paths::{AppConfig, AppPaths};
    use crate::tela::client::RenderController;
    use crate::tela::supervisor::TelaSupervisor;
    use tokio::sync::RwLock;

    fn test_paths(tag: &str) -> AppPaths {
        let tmp = std::env::temp_dir().join(format!(
            "tela_mcp_test_{}_{}",
            tag,
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        let paths = AppPaths {
            portable: false,
            root_dir: tmp.clone(),
            models_dir: tmp.join("models"),
            projects_dir: tmp.join("projects"),
            outputs_dir: tmp.join("outputs"),
            data_dir: tmp.join("data"),
            cache_dir: tmp.join("data").join("cache"),
            spill_dir: tmp.join("data").join("spill"),
            live_preview_dir: tmp.join("data").join("live_preview"),
            logs_dir: tmp.join("data").join("logs"),
            config_path: tmp.join("data").join("config.json"),
            tela_runtime_dir: tmp.join("runtime"),
            tela_bin: tmp.join("runtime").join("tela.exe"),
            ffmpeg_bin: tmp.join("runtime").join("ffmpeg.exe"),
            ffprobe_bin: tmp.join("runtime").join("ffprobe.exe"),
        };
        paths.ensure_dirs().unwrap();
        paths
    }

    #[tokio::test]
    async fn test_mcp_http_e2e_auth_handshake_tools_and_access_mode() {
        let paths = test_paths("e2e");
        let mut cfg = AppConfig::default();
        cfg.mcp.token = "mcp_test_secret_token_123".to_string();
        cfg.mcp.access_mode = "full".to_string();
        let config = Arc::new(RwLock::new(cfg));

        let ctx = McpContext {
            app: None,
            paths: paths.clone(),
            config: config.clone(),
            media_server: None,
            supervisor: Arc::new(TelaSupervisor::new(paths.clone())),
            render_ctrl: Arc::new(RenderController::new()),
            tasks: Arc::new(McpTaskRegistry::new()),
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = oneshot::channel();
        let router = build_mcp_router(ctx);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}/mcp");

        // 1. 无令牌请求应返回 401
        let unauth = client
            .post(&url)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 2. initialize 握手成功并返回指令与协议版本
        let init_resp: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name":"test","version":"1.0"} }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(init_resp["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "TELA Studio");

        // 3. full 模式列出全部工具并成功创建/编排/预检工程
        let list_full: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let full_tools = list_full["result"]["tools"].as_array().unwrap();
        let full_count = full_tools.len();
        assert!(full_count >= 41, "expected >= 41 MCP tools, got {full_count}");
        let tool_names: Vec<&str> = full_tools
            .iter()
            .filter_map(|t| t.get("name").and_then(|v| v.as_str()))
            .collect();
        for required in [
            "tela_get_task_status",
            "tela_get_storage_diagnostics",
            "tela_cleanup_caches",
            "tela_quick_run_image",
            "tela_quick_upscale_video",
            "tela_quick_promote_to_project",
            "tela_history_list",
            "tela_history_get",
            "tela_list_assets",
            "tela_list_model_packs",
            "tela_get_config",
            "tela_update_config",
            "tela_director_manage_audio_tracks",
            "tela_director_manage_takes",
            "tela_detect_video_scenes",
            "tela_create_refmod",
            "tela_delete_refmod",
        ] {
            assert!(
                tool_names.contains(&required),
                "missing expected MCP tool: {required}"
            );
        }

        let created: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_create_project",
                    "arguments": {
                        "title": "MCP 测试短片",
                        "aspectRatio": "16:9",
                        "commonPrompt": "电影写实光影",
                        "shots": [{ "title": "开场", "prompt": "雨夜街景慢推镜头", "durationSec": 5 }]
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["result"]["isError"], false);
        let project_id = created["result"]["structuredContent"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        // 4. 零成本预检通过
        let validated: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_validate_project",
                    "arguments": { "projectId": project_id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(validated["result"]["structuredContent"]["ok"], true);

        // 4b. 验证配置新字段（auto + videoVaePrecision）、model_patches 分类、高级分镜字段与源视频管理
        let upd_cfg: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 41,
                "method": "tools/call",
                "params": {
                    "name": "tela_update_config",
                    "arguments": { "quantProfile": "auto", "videoVaePrecision": "fp16" }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(upd_cfg["result"]["isError"], false);
        assert_eq!(upd_cfg["result"]["structuredContent"]["config"]["quantProfile"], "auto");
        assert_eq!(upd_cfg["result"]["structuredContent"]["config"]["videoVaePrecision"], "fp16");

        let patches_res: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "tela_list_models",
                    "arguments": { "category": "model_patches" }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patches_res["result"]["isError"], false);
        assert!(patches_res["result"]["structuredContent"]["modelPatches"].is_array());

        let fake_src = paths.cache_dir.join("src_clip.mp4");
        std::fs::write(&fake_src, b"fake_mp4").unwrap();
        let set_src: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 43,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_manage_assets",
                    "arguments": {
                        "projectId": project_id,
                        "action": "set_source_video",
                        "localPath": fake_src.to_string_lossy().to_string()
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(set_src["result"]["isError"], false);
        assert!(set_src["result"]["structuredContent"]["sourceClip"]["relPath"].is_string());

        let arrange_adv: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 44,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_arrange_shots",
                    "arguments": {
                        "projectId": project_id,
                        "action": "update",
                        "shotIndex": 0,
                        "compact": false,
                        "shot": {
                            "mode": "v2v",
                            "durationSec": 20,
                            "remakeEnabled": true,
                            "remakeMode": "edit",
                            "sourceStartSec": 1.0,
                            "sourceEndSec": 6.0,
                            "controlRelPath": "projects/missing/depth.png",
                            "controlStart": 0.1,
                            "controlEnd": 0.8,
                            "refImageSize": "1280",
                            "continuityRedraw": 0.15
                        }
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(arrange_adv["result"]["isError"], false);
        let shot0 = &arrange_adv["result"]["structuredContent"]["shots"][0];
        assert_eq!(shot0["remakeEnabled"], true);
        assert_eq!(shot0["remakeMode"], "edit");
        assert_eq!(shot0["controlStart"], 0.1);
        assert_eq!(shot0["controlEnd"], 0.8);
        assert_eq!(shot0["refImageSize"], "1280");
        assert_eq!(shot0["sourceStartSec"], 1.0);
        assert_eq!(
            arrange_adv["result"]["structuredContent"]["sourceTimeline"]["clips"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // ControlNet > 15s 且文件缺失应在 validate_project 中报错
        let val_err: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 45,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_validate_project",
                    "arguments": { "projectId": project_id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(val_err["result"]["structuredContent"]["ok"], false);
        assert!(val_err["result"]["structuredContent"]["errorCount"].as_u64().unwrap() >= 2);

        // 4c. 验证 async=true 后台异步任务提交与 tela_get_task_status 轮询，以及 Accept: text/event-stream SSE 响应
        let async_submit: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 46,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_export_movie",
                    "arguments": { "projectId": project_id, "async": true }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(async_submit["result"]["structuredContent"]["async"], true);
        let task_id = async_submit["result"]["structuredContent"]["taskId"]
            .as_str()
            .unwrap()
            .to_string();
        tokio::time::sleep(Duration::from_millis(80)).await;
        let task_status: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 47,
                "method": "tools/call",
                "params": {
                    "name": "tela_get_task_status",
                    "arguments": { "taskId": task_id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(task_status["result"]["isError"], false);
        assert_eq!(task_status["result"]["structuredContent"]["task"]["status"], "failed");

        let sse_resp = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 48,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_export_movie",
                    "arguments": { "projectId": project_id }
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(sse_resp.status(), StatusCode::OK);
        let ct = sse_resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.contains("text/event-stream"), "expected SSE content-type, got {ct}");
        let sse_text = sse_resp.text().await.unwrap();
        assert!(sse_text.contains("event: message"));
        assert!(sse_text.contains("\"jsonrpc\":\"2.0\""));

        // 4d. 验证存储诊断与缓存清理工具
        let storage_diag: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 49,
                "method": "tools/call",
                "params": {
                    "name": "tela_get_storage_diagnostics",
                    "arguments": {}
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(storage_diag["result"]["isError"], false);
        assert!(storage_diag["result"]["structuredContent"]["reclaimableBytes"].is_number());

        // 5. 切换为 read_only 模式后立即生效：仅保留只读工具并拒绝写入工具
        config.write().await.mcp.access_mode = "read_only".to_string();
        let list_ro: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({"jsonrpc":"2.0","id":5,"method":"tools/list","params":{}}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ro_count = list_ro["result"]["tools"].as_array().unwrap().len();
        assert!(ro_count < full_count && ro_count >= 5);

        let blocked_write: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "tela_director_delete_project",
                    "arguments": { "projectId": project_id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(blocked_write["result"]["isError"], true);

        // 6. 读取内置导演提示词指南资源与 Prompt 模板
        let guide_res: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "resources/read",
                "params": { "uri": "tela://director/prompt-guide" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(guide_res["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("MiniMax H3"));

        // 7. 验证新增只读工具与生成历史 / 模型套餐资源
        for (req_id, tool_name) in [
            (8, "tela_history_list"),
            (9, "tela_list_assets"),
            (10, "tela_list_model_packs"),
            (11, "tela_get_config"),
        ] {
            let res: Value = client
                .post(&url)
                .header("Authorization", "Bearer mcp_test_secret_token_123")
                .header("MCP-Protocol-Version", "2025-06-18")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "method": "tools/call",
                    "params": { "name": tool_name, "arguments": {} }
                }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(res["result"]["isError"], false, "tool {tool_name} failed");
        }

        let hist_res: Value = client
            .post(&url)
            .header("Authorization", "Bearer mcp_test_secret_token_123")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "resources/read",
                "params": { "uri": "tela://history/recent" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(hist_res["result"]["contents"][0]["text"].is_string());

        let _ = tx.send(());
        let _ = server_task.await;
        let _ = std::fs::remove_dir_all(&paths.root_dir);
    }

    #[tokio::test]
    async fn test_cloud_mcp_router_enabled_gate_and_origin() {
        let paths = test_paths("cloud");
        let mut cfg = AppConfig::default();
        cfg.mcp.enabled = false;
        cfg.mcp.token = "mcp_cloud_token_999".to_string();
        cfg.mcp.access_mode = "read_only".to_string();
        let config = Arc::new(RwLock::new(cfg));

        let ctx = McpContext {
            app: None,
            paths: paths.clone(),
            config: config.clone(),
            media_server: None,
            supervisor: Arc::new(TelaSupervisor::new(paths.clone())),
            render_ctrl: Arc::new(RenderController::new()),
            tasks: Arc::new(McpTaskRegistry::new()),
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = oneshot::channel();
        let router = build_cloud_mcp_router(ctx);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}/mcp");

        // 1. MCP 关闭时应返回 503
        let disabled = client
            .post(&url)
            .header("Authorization", "Bearer mcp_cloud_token_999")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"ping"}))
            .send()
            .await
            .unwrap();
        assert_eq!(disabled.status(), StatusCode::SERVICE_UNAVAILABLE);

        // 2. 开启 MCP 后，允许无 Origin 及同源云端域名
        config.write().await.mcp.enabled = true;
        let ok_resp = client
            .post(&url)
            .header("Authorization", "Bearer mcp_cloud_token_999")
            .header("X-Forwarded-Host", "demo-8188.container.x-gpu.com")
            .header("Origin", "https://demo-8188.container.x-gpu.com")
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"ping"}))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        // 3. 第三方跨站 Origin 应被拒绝 (403)
        let evil_resp = client
            .post(&url)
            .header("Authorization", "Bearer mcp_cloud_token_999")
            .header("X-Forwarded-Host", "demo-8188.container.x-gpu.com")
            .header("Origin", "https://evil.example.com")
            .json(&json!({"jsonrpc":"2.0","id":3,"method":"ping"}))
            .send()
            .await
            .unwrap();
        assert_eq!(evil_resp.status(), StatusCode::FORBIDDEN);

        let _ = tx.send(());
        let _ = server_task.await;
        let _ = std::fs::remove_dir_all(&paths.root_dir);
    }
}
