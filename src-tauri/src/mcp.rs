use crate::config;
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    /// "stdio" | "http" (auto-supports Streamable HTTP + legacy SSE)
    pub transport: String,
    pub enabled: bool,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub description: String,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            transport: "stdio".to_string(),
            enabled: true,
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpStore {
    pub servers: Vec<McpServerConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub server_id: String,
    pub server_name: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProbeResult {
    pub server_id: String,
    pub ok: bool,
    pub latency_ms: u128,
    pub server_info: String,
    pub tools: Vec<McpToolInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolCallResult {
    pub ok: bool,
    pub server_id: String,
    pub tool_name: String,
    pub latency_ms: u128,
    pub content_text: String,
    pub raw: Value,
    pub error: Option<String>,
}

pub fn load_servers() -> Vec<McpServerConfig> {
    let path = config::mcp_servers_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let clean = raw.trim_start_matches('\u{feff}');
    serde_json::from_str::<McpStore>(clean)
        .map(|s| s.servers)
        .unwrap_or_default()
}

pub fn save_servers(servers: &[McpServerConfig]) -> Result<()> {
    let path = config::mcp_servers_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let store = McpStore {
        servers: servers.to_vec(),
    };
    let body = serde_json::to_string_pretty(&store)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{body}\n"))?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn upsert_server(mut server: McpServerConfig) -> Result<Vec<McpServerConfig>> {
    if server.id.trim().is_empty() {
        let slug: String = server
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-').to_string();
        server.id = if slug.is_empty() {
            format!("mcp-{}", chrono::Utc::now().timestamp_millis())
        } else {
            slug
        };
    }
    if server.name.trim().is_empty() {
        server.name = server.id.clone();
    }
    if server.transport != "http" && server.transport != "stdio" {
        server.transport = if !server.url.trim().is_empty() && server.command.trim().is_empty() {
            "http".to_string()
        } else {
            "stdio".to_string()
        };
    }

    let mut list = load_servers();
    if let Some(existing) = list.iter_mut().find(|s| s.id == server.id) {
        *existing = server;
    } else {
        list.push(server);
    }
    save_servers(&list)?;
    Ok(list)
}

pub fn delete_server(server_id: &str) -> Result<Vec<McpServerConfig>> {
    let mut list = load_servers();
    list.retain(|s| s.id != server_id);
    save_servers(&list)?;
    Ok(list)
}

/// Import standard Claude Desktop / Cursor / Antigravity `mcpServers` JSON snippet!
pub fn import_from_json(raw_json: &str) -> Result<(usize, Vec<McpServerConfig>)> {
    let clean = raw_json.trim().trim_start_matches('\u{feff}');
    let val: Value = serde_json::from_str(clean).context("JSON 格式无效，请检查括号与引号")?;

    let mut imported = 0usize;
    let mut list = load_servers();

    // Format 1: { "mcpServers": { "id": { "command": ..., "args": ..., "env": ... } } }
    if let Some(map) = val.get("mcpServers").and_then(|v| v.as_object()) {
        for (id, entry) in map {
            let srv = parse_standard_entry(id, entry);
            if let Some(existing) = list.iter_mut().find(|s| s.id == srv.id) {
                *existing = srv;
            } else {
                list.push(srv);
            }
            imported += 1;
        }
    } else if let Some(arr) = val.get("servers").and_then(|v| v.as_array()) {
        // Format 2: FolioMind native { "servers": [ ... ] }
        for item in arr {
            if let Ok(srv) = serde_json::from_value::<McpServerConfig>(item.clone()) {
                if let Some(existing) = list.iter_mut().find(|s| s.id == srv.id) {
                    *existing = srv;
                } else {
                    list.push(srv);
                }
                imported += 1;
            }
        }
    } else if let Some(obj) = val.as_object() {
        // Format 3: Direct map { "winshun": { "command": ... } } or single server object
        if obj.contains_key("command") || obj.contains_key("url") {
            let id = obj
                .get("id")
                .and_then(|v| v.as_str())
                .or_else(|| obj.get("name").and_then(|v| v.as_str()))
                .unwrap_or("custom-mcp");
            let srv = parse_standard_entry(id, &val);
            if let Some(existing) = list.iter_mut().find(|s| s.id == srv.id) {
                *existing = srv;
            } else {
                list.push(srv);
            }
            imported += 1;
        } else {
            for (id, entry) in obj {
                if entry.is_object() {
                    let srv = parse_standard_entry(id, entry);
                    if let Some(existing) = list.iter_mut().find(|s| s.id == srv.id) {
                        *existing = srv;
                    } else {
                        list.push(srv);
                    }
                    imported += 1;
                }
            }
        }
    }

    if imported == 0 {
        anyhow::bail!("未在 JSON 中识别到有效的 mcpServers 或服务器配置项");
    }
    save_servers(&list)?;
    Ok((imported, list))
}

fn parse_standard_entry(id: &str, entry: &Value) -> McpServerConfig {
    let command = entry
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let url = entry
        .get("url")
        .or_else(|| entry.get("serverUrl"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let args = entry
        .get("args")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let env = entry
        .get("env")
        .and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let headers = entry
        .get("headers")
        .and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let transport = entry
        .get("transport")
        .and_then(|v| v.as_str())
        .map(String::from)
        .unwrap_or_else(|| {
            if !url.is_empty() && command.is_empty() {
                "http".to_string()
            } else {
                "stdio".to_string()
            }
        });
    let name = entry
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(id)
        .to_string();
    let description = entry
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    McpServerConfig {
        id: id.to_string(),
        name,
        transport,
        enabled: true,
        command,
        args,
        env,
        url,
        headers,
        description,
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust JSON-RPC 2.0 Stdio MCP Transport
// ---------------------------------------------------------------------------
async fn stdio_exchange(
    srv: &McpServerConfig,
    method: &str,
    params: Value,
    timeout_secs: u64,
) -> Result<(String, Value)> {
    if srv.command.trim().is_empty() {
        anyhow::bail!("Stdio MCP 缺少 command 启动命令");
    }

    let mut cmd = if Path::new(&srv.command).exists()
        || srv.command.to_lowercase().ends_with(".exe")
    {
        let mut c = Command::new(&srv.command);
        c.args(&srv.args);
        c
    } else {
        // Resolve .cmd/.bat/PATH commands (npx, uvx, node, python) reliably on Windows
        let mut c = Command::new("cmd");
        c.arg("/C").arg(&srv.command).args(&srv.args);
        c
    };

    for (k, v) in &srv.env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动 MCP 进程: {}", srv.command))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("failed to open MCP stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("failed to open MCP stdout"))?;
    let mut reader = BufReader::new(stdout);

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "FolioMind", "version": "1.1.0" }
        }
    });
    stdin
        .write_all(format!("{}\n", serde_json::to_string(&init_req)?).as_bytes())
        .await?;
    stdin.flush().await?;

    let init_resp = read_jsonrpc_by_id(&mut reader, 1, Duration::from_secs(timeout_secs)).await?;
    let server_info = init_resp
        .get("result")
        .and_then(|r| r.get("serverInfo"))
        .map(|si| {
            let n = si.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let ver = si.get("version").and_then(|v| v.as_str()).unwrap_or("");
            if ver.is_empty() {
                n.to_string()
            } else {
                format!("{n} v{ver}")
            }
        })
        .unwrap_or_else(|| srv.name.clone());

    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    stdin
        .write_all(format!("{}\n", serde_json::to_string(&notif)?).as_bytes())
        .await?;

    let op_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    stdin
        .write_all(format!("{}\n", serde_json::to_string(&op_req)?).as_bytes())
        .await?;
    stdin.flush().await?;

    let op_resp = read_jsonrpc_by_id(&mut reader, 2, Duration::from_secs(timeout_secs)).await?;
    let _ = child.kill().await;

    if let Some(err) = op_resp.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("MCP returned JSON-RPC error");
        anyhow::bail!("{msg}");
    }
    Ok((server_info, op_resp.get("result").cloned().unwrap_or(Value::Null)))
}

async fn read_jsonrpc_by_id(
    reader: &mut BufReader<tokio::process::ChildStdout>,
    target_id: u64,
    timeout: Duration,
) -> Result<Value> {
    tokio::time::timeout(timeout, async {
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                anyhow::bail!("MCP 进程在返回响应前意外关闭");
            }
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                let id_matches = val
                    .get("id")
                    .and_then(|v| v.as_u64())
                    .map(|id| id == target_id)
                    .unwrap_or(false);
                if id_matches {
                    return Ok(val);
                }
            }
        }
    })
    .await
    .map_err(|_| anyhow!("等待 MCP 响应超时（{}s）", timeout.as_secs()))?
}

// ---------------------------------------------------------------------------
// Pure-Rust Streamable HTTP & Legacy SSE MCP Transport
// ---------------------------------------------------------------------------
async fn http_exchange(
    srv: &McpServerConfig,
    method: &str,
    params: Value,
    timeout_secs: u64,
) -> Result<(String, Value)> {
    if srv.url.trim().is_empty() {
        anyhow::bail!("HTTP/SSE MCP 缺少 URL 地址");
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()?;

    let mut req = client
        .post(&srv.url)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json");
    for (k, v) in &srv.headers {
        req = req.header(k, v);
    }

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "FolioMind", "version": "1.1.0" }
        }
    });
    let resp = req.json(&init_req).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!(
            "HTTP MCP 连接失败（HTTP {}），请检查 URL 或鉴权 Header",
            resp.status()
        );
    }

    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let init_text = resp.text().await?;
    let init_val = extract_json_or_sse_payload(&init_text)?;
    let server_info = init_val
        .get("result")
        .and_then(|r| r.get("serverInfo"))
        .and_then(|si| si.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(&srv.name)
        .to_string();

    let mut op_req = client
        .post(&srv.url)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json");
    if let Some(sid) = &session_id {
        op_req = op_req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in &srv.headers {
        op_req = op_req.header(k, v);
    }
    let op_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    let op_resp = op_req.json(&op_body).send().await?;
    if !op_resp.status().is_success() {
        anyhow::bail!("MCP 调用失败（HTTP {}）", op_resp.status());
    }
    let op_text = op_resp.text().await?;
    let op_val = extract_json_or_sse_payload(&op_text)?;
    if let Some(err) = op_val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("MCP returned JSON-RPC error");
        anyhow::bail!("{msg}");
    }
    Ok((server_info, op_val.get("result").cloned().unwrap_or(Value::Null)))
}

fn extract_json_or_sse_payload(raw: &str) -> Result<Value> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        return Ok(serde_json::from_str(trimmed)?);
    }
    // Parse SSE `data: {...}` lines
    for line in trimmed.lines().rev() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("data:") {
            let payload = rest.trim();
            if payload.starts_with('{') {
                if let Ok(v) = serde_json::from_str::<Value>(payload) {
                    return Ok(v);
                }
            }
        }
    }
    anyhow::bail!("无法解析 HTTP/SSE MCP 响应: {}", &trimmed[..trimmed.len().min(180)])
}

async fn execute_mcp(
    srv: &McpServerConfig,
    method: &str,
    params: Value,
    timeout_secs: u64,
) -> Result<(String, Value)> {
    if srv.transport == "http" {
        http_exchange(srv, method, params, timeout_secs).await
    } else {
        stdio_exchange(srv, method, params, timeout_secs).await
    }
}

/// Probe a configured MCP server: handshake + discover all exposed tools!
pub async fn probe_server(server_id: &str) -> McpProbeResult {
    let t0 = Instant::now();
    let servers = load_servers();
    let Some(srv) = servers.into_iter().find(|s| s.id == server_id) else {
        return McpProbeResult {
            server_id: server_id.to_string(),
            ok: false,
            latency_ms: 0,
            server_info: String::new(),
            tools: vec![],
            error: Some(format!("未找到 MCP 服务器: {server_id}")),
        };
    };

    match execute_mcp(&srv, "tools/list", json!({}), 25).await {
        Ok((info, result)) => {
            let tools = result
                .get("tools")
                .and_then(|t| t.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let name = item.get("name")?.as_str()?.to_string();
                            let desc = item
                                .get("description")
                                .and_then(|d| d.as_str())
                                .unwrap_or("")
                                .to_string();
                            let schema = item
                                .get("inputSchema")
                                .cloned()
                                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                            Some(McpToolInfo {
                                server_id: srv.id.clone(),
                                server_name: srv.name.clone(),
                                name,
                                description: desc,
                                input_schema: schema,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            McpProbeResult {
                server_id: srv.id,
                ok: true,
                latency_ms: t0.elapsed().as_millis(),
                server_info: info,
                tools,
                error: None,
            }
        }
        Err(e) => McpProbeResult {
            server_id: srv.id,
            ok: false,
            latency_ms: t0.elapsed().as_millis(),
            server_info: String::new(),
            tools: vec![],
            error: Some(e.to_string()),
        },
    }
}

/// Call a specific MCP tool with JSON arguments and extract clean readable text output!
pub async fn call_tool(
    server_id: &str,
    tool_name: &str,
    arguments: Value,
) -> McpToolCallResult {
    let t0 = Instant::now();
    let servers = load_servers();
    let Some(srv) = servers.into_iter().find(|s| s.id == server_id) else {
        return McpToolCallResult {
            ok: false,
            server_id: server_id.to_string(),
            tool_name: tool_name.to_string(),
            latency_ms: 0,
            content_text: String::new(),
            raw: Value::Null,
            error: Some(format!("未找到 MCP 服务器: {server_id}")),
        };
    };

    let args_obj = if arguments.is_object() {
        arguments
    } else {
        json!({})
    };

    match execute_mcp(
        &srv,
        "tools/call",
        json!({ "name": tool_name, "arguments": args_obj }),
        45,
    )
    .await
    {
        Ok((_, result)) => {
            let content_text = format_mcp_content(&result);
            let is_err = result
                .get("isError")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            McpToolCallResult {
                ok: !is_err,
                server_id: srv.id,
                tool_name: tool_name.to_string(),
                latency_ms: t0.elapsed().as_millis(),
                content_text,
                raw: result,
                error: if is_err {
                    Some("工具返回了错误标记 (isError=true)".to_string())
                } else {
                    None
                },
            }
        }
        Err(e) => McpToolCallResult {
            ok: false,
            server_id: srv.id,
            tool_name: tool_name.to_string(),
            latency_ms: t0.elapsed().as_millis(),
            content_text: String::new(),
            raw: Value::Null,
            error: Some(e.to_string()),
        },
    }
}

fn format_mcp_content(result: &Value) -> String {
    if let Some(arr) = result.get("content").and_then(|c| c.as_array()) {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|item| {
                if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                    Some(t.to_string())
                } else {
                    serde_json::to_string_pretty(item).ok()
                }
            })
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(result).unwrap_or_default()
}

/// Self-test FolioMind's own `--mcp` Stdio Server via a real JSON-RPC 2.0 handshake!
pub async fn probe_self_mcp_server() -> McpProbeResult {
    let t0 = Instant::now();
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let self_srv = McpServerConfig {
        id: "foliomind".into(),
        name: "FolioMind".into(),
        transport: "stdio".into(),
        enabled: true,
        command: exe,
        args: vec!["--mcp".into()],
        env: HashMap::new(),
        url: String::new(),
        headers: HashMap::new(),
        description: String::new(),
    };
    match stdio_exchange(&self_srv, "tools/list", json!({}), 15).await {
        Ok((info, result)) => {
            let tools = result
                .get("tools")
                .and_then(|t| t.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let name = item.get("name")?.as_str()?.to_string();
                            let desc = item
                                .get("description")
                                .and_then(|d| d.as_str())
                                .unwrap_or("")
                                .to_string();
                            let schema = item
                                .get("inputSchema")
                                .cloned()
                                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                            Some(McpToolInfo {
                                server_id: "foliomind".into(),
                                server_name: "FolioMind".into(),
                                name,
                                description: desc,
                                input_schema: schema,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            McpProbeResult {
                server_id: "foliomind".into(),
                ok: true,
                latency_ms: t0.elapsed().as_millis(),
                server_info: info,
                tools,
                error: None,
            }
        }
        Err(e) => McpProbeResult {
            server_id: "foliomind".into(),
            ok: false,
            latency_ms: t0.elapsed().as_millis(),
            server_info: String::new(),
            tools: vec![],
            error: Some(e.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_standard_mcp_servers_json_format() {
        let sample = r#"{
            "mcpServers": {
                "demo-stdio": {
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-memory"],
                    "env": { "FOO": "bar" }
                },
                "demo-http": {
                    "url": "https://example.com/mcp",
                    "headers": { "Authorization": "Bearer test" }
                }
            }
        }"#;
        let val: Value = serde_json::from_str(sample).unwrap();
        let map = val["mcpServers"].as_object().unwrap();
        let s1 = parse_standard_entry("demo-stdio", &map["demo-stdio"]);
        let s2 = parse_standard_entry("demo-http", &map["demo-http"]);
        assert_eq!(s1.transport, "stdio");
        assert_eq!(s1.command, "npx");
        assert_eq!(s1.env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(s2.transport, "http");
        assert_eq!(s2.url, "https://example.com/mcp");
    }

    #[test]
    fn sse_payload_extractor_handles_event_stream() {
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n\n";
        let v = extract_json_or_sse_payload(sse).unwrap();
        assert_eq!(v["id"], 2);
    }
}
