//! MCP JSON-RPC 2.0 方法分发器与内置资源读取

use serde_json::{json, Value};

use crate::history;
use crate::mcp::access::McpAccessMode;
use crate::mcp::guides::{
    get_mcp_prompt, list_mcp_prompts, list_mcp_resource_templates, list_mcp_resources,
    DIRECTOR_GUIDE_MARKDOWN, H3_BASE_EN_GUIDE_MARKDOWN, H3_PROMPT_GUIDE_MARKDOWN,
    H3_REF2VA_EN_GUIDE_MARKDOWN, MCP_DEFAULT_PROTOCOL, MCP_INSTRUCTIONS, MCP_SERVER_NAME,
    MCP_SERVER_VERSION, MCP_SUPPORTED_PROTOCOLS,
};
use crate::mcp::tools::{
    dispatch_tool, list_visible_tools_json, summarize_project_for_agent, McpContext,
};
use crate::project::store;

pub(super) async fn handle_jsonrpc_message(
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
    if uri == "tela://director/prompt-guide-ref2va-en" {
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": H3_REF2VA_EN_GUIDE_MARKDOWN
            }]
        }));
    }
    if uri == "tela://director/prompt-guide-base-en" {
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": H3_BASE_EN_GUIDE_MARKDOWN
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

pub(super) fn jsonrpc_err(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

