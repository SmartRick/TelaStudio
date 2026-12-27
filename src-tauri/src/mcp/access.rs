//! MCP 访问控制与安全鉴权（参考 pixlab mcpAccess 纯函数设计，便于单测）。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAccessMode {
    ReadOnly,
    Full,
}

impl McpAccessMode {
    pub fn from_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read_only" | "readonly" | "read" | "request" | "auto" => Self::ReadOnly,
            _ => Self::Full,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRisk {
    Read,
    Write,
    Execute,
}

impl ToolRisk {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
        }
    }
}

pub fn is_tool_allowed(risk: ToolRisk, mode: McpAccessMode) -> bool {
    match mode {
        McpAccessMode::Full => true,
        McpAccessMode::ReadOnly => risk == ToolRisk::Read,
    }
}

pub fn not_allowed_message(name: &str, risk: ToolRisk) -> String {
    format!(
        "工具 {name}（{}）当前不可用：MCP 访问权限目前为「仅只读模式」，请在「系统设置 → MCP 服务」切换为「完全访问」后再调用写入或渲染类工具。",
        risk.as_str()
    )
}

/// 常数时间比较 Bearer Token，防止时序侧信道
pub fn verify_bearer_token(auth_header: Option<&str>, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    let Some(header) = auth_header else {
        return false;
    };
    let expected = format!("Bearer {expected_token}");
    let a = header.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 从 Origin 或 Host 头中提取小写主机名（不含协议与端口）
fn extract_host_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let host_port = without_scheme.split('/').next().unwrap_or("");
    if host_port.starts_with('[') {
        host_port
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    }
}

/// 仅允许无 Origin 或本机回环 Origin（防止浏览器网页 CSRF 探测本地 MCP 端口）
pub fn is_allowed_loopback_origin(origin: Option<&str>) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let host = extract_host_name(raw);
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// 云端同端口 `/mcp` 的 Origin 校验：
/// - 允许无 Origin（所有标准桌面/CLI/SDK MCP 客户端均不发送 Origin）
/// - 允许本机回环 Origin
/// - 允许与当前请求 Host / X-Forwarded-Host 同源的 Origin（兼容云平台反向代理域名）
/// - 可通过环境变量 `TELA_MCP_ALLOW_ORIGINS` 追加允许的主机名（逗号分隔，或 `*`）
pub fn is_allowed_cloud_origin(origin: Option<&str>, request_host: Option<&str>) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if is_allowed_loopback_origin(Some(raw)) {
        return true;
    }
    let origin_host = extract_host_name(raw).to_ascii_lowercase();
    if origin_host.is_empty() {
        return false;
    }
    if let Some(req_h) = request_host.map(str::trim).filter(|s| !s.is_empty()) {
        // 兼容反向代理可能拼接的多级 X-Forwarded-Host（取首段）
        let first = req_h.split(',').next().unwrap_or(req_h);
        if extract_host_name(first).eq_ignore_ascii_case(&origin_host) {
            return true;
        }
    }
    if let Ok(extra) = std::env::var("TELA_MCP_ALLOW_ORIGINS") {
        for item in extra.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if item == "*" || extract_host_name(item).eq_ignore_ascii_case(&origin_host) {
                return true;
            }
        }
    }
    false
}

/// 生成 `mcp_` 前缀的 48 字符高熵随机十六进制令牌
pub fn generate_mcp_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("mcp_{}", hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_access_mode_filtering() {
        assert!(is_tool_allowed(ToolRisk::Read, McpAccessMode::ReadOnly));
        assert!(!is_tool_allowed(ToolRisk::Write, McpAccessMode::ReadOnly));
        assert!(!is_tool_allowed(ToolRisk::Execute, McpAccessMode::ReadOnly));

        assert!(is_tool_allowed(ToolRisk::Read, McpAccessMode::Full));
        assert!(is_tool_allowed(ToolRisk::Write, McpAccessMode::Full));
        assert!(is_tool_allowed(ToolRisk::Execute, McpAccessMode::Full));
    }

    #[test]
    fn test_token_and_origin_guards() {
        assert!(verify_bearer_token(Some("Bearer mcp_abc123"), "mcp_abc123"));
        assert!(!verify_bearer_token(Some("Bearer wrong"), "mcp_abc123"));
        assert!(!verify_bearer_token(None, "mcp_abc123"));
        assert!(!verify_bearer_token(Some("Bearer "), ""));

        assert!(is_allowed_loopback_origin(None));
        assert!(is_allowed_loopback_origin(Some("http://127.0.0.1:1420")));
        assert!(is_allowed_loopback_origin(Some("http://localhost:3000")));
        assert!(is_allowed_loopback_origin(Some("http://[::1]:8080")));
        assert!(!is_allowed_loopback_origin(Some("https://evil.example.com")));

        assert!(is_allowed_cloud_origin(None, None));
        assert!(is_allowed_cloud_origin(
            Some("https://demo-8188.container.x-gpu.com"),
            Some("demo-8188.container.x-gpu.com")
        ));
        assert!(is_allowed_cloud_origin(
            Some("http://127.0.0.1:8188"),
            Some("demo-8188.container.x-gpu.com")
        ));
        assert!(!is_allowed_cloud_origin(
            Some("https://evil.example.com"),
            Some("demo-8188.container.x-gpu.com")
        ));
    }
}
