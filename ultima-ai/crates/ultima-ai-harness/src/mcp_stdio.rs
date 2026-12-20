//! Optional local MCP (Model Context Protocol) JSON-RPC 2.0 stdio client.
//!
//! Strictly local stdio only (no network transport, no shell execution), OFF by default,
//! and gated by explicit one-time user approval per server in `~/.config/ultima/mcp-servers.json`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerEntry {
    pub id: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    /// Must be explicitly confirmed by the user before Ultima Assistant ever spawns this server.
    #[serde(default)]
    pub approved: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServersConfig {
    /// Global opt-in switch (off by default).
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub servers: Vec<McpServerEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteMcpTool {
    pub server_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
}

pub fn default_mcp_config_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/mcp-servers.json")
}

pub fn load_mcp_config(path: &Path) -> McpServersConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_mcp_config(path: &Path, cfg: &McpServersConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(cfg).unwrap_or_default())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Validate a stdio MCP server binary command (never a shell snippet or traversal path).
pub fn validate_mcp_command(command: &str) -> Result<(), String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("MCP server command cannot be empty".into());
    }
    if trimmed.contains("..") {
        return Err("MCP server command must not contain `..`".into());
    }
    const FORBIDDEN: &[char] = &[';', '|', '&', '$', '`', '\n', '\r', '>', '<'];
    if trimmed.chars().any(|c| FORBIDDEN.contains(&c)) {
        return Err(format!(
            "MCP server command `{trimmed}` contains disallowed shell metacharacters"
        ));
    }
    Ok(())
}

/// Encode `(server_id, tool_name)` as an OpenAI-safe tool name `mcp__<server_id>__<tool_name>`.
pub fn encode_mcp_tool_name(server_id: &str, tool_name: &str) -> String {
    let sanitize = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!("mcp__{}__{}", sanitize(server_id), sanitize(tool_name))
        .chars()
        .take(64)
        .collect()
}

pub fn to_openai_tool(tool: &RemoteMcpTool) -> Value {
    let params = if tool.input_schema.is_object() {
        tool.input_schema.clone()
    } else {
        json!({ "type": "object", "additionalProperties": true })
    };
    json!({
        "type": "function",
        "function": {
            "name": encode_mcp_tool_name(&tool.server_id, &tool.name),
            "description": format!("[MCP:{}] {}", tool.server_id, tool.description),
            "parameters": params,
        }
    })
}

async fn send_json_line<W: AsyncWrite + Unpin>(writer: &mut W, msg: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(msg).map_err(|e| format!("JSON encode error: {e}"))?;
    line.push('\n');
    tokio::time::timeout(MCP_IO_TIMEOUT, writer.write_all(line.as_bytes()))
        .await
        .map_err(|_| "Timed out writing to MCP stdio server".to_string())?
        .map_err(|e| format!("Failed writing to MCP stdio server: {e}"))?;
    tokio::time::timeout(MCP_IO_TIMEOUT, writer.flush())
        .await
        .map_err(|_| "Timed out flushing MCP stdio server".to_string())?
        .map_err(|e| format!("Failed flushing MCP stdio server: {e}"))?;
    Ok(())
}

async fn read_response_for_id<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    expected_id: u64,
) -> Result<Value, String> {
    for _ in 0..32 {
        let mut line = String::new();
        let n = tokio::time::timeout(MCP_IO_TIMEOUT, reader.read_line(&mut line))
            .await
            .map_err(|_| "Timed out waiting for MCP stdio server reply".to_string())?
            .map_err(|e| format!("Failed reading from MCP stdio server: {e}"))?;
        if n == 0 {
            return Err("MCP stdio server closed stdout before replying".into());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if val.get("id").and_then(Value::as_u64) == Some(expected_id) {
            if let Some(err) = val.get("error") {
                return Err(format!("MCP server returned JSON-RPC error: {err}"));
            }
            return Ok(val.get("result").cloned().unwrap_or(Value::Null));
        }
    }
    Err(format!(
        "Did not receive JSON-RPC response id={expected_id} from MCP server"
    ))
}

async fn mcp_handshake<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    reader: &mut BufReader<R>,
    writer: &mut W,
) -> Result<(), String> {
    send_json_line(
        writer,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "ultima-assistant", "version": "0.1.0" }
            }
        }),
    )
    .await?;
    let _ = read_response_for_id(reader, 1).await?;
    send_json_line(
        writer,
        &json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
    )
    .await?;
    Ok(())
}

/// Perform `initialize` + `tools/list` over an arbitrary async stdio transport.
pub async fn list_tools_over_streams<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    server_id: &str,
    read_half: R,
    mut write_half: W,
) -> Result<Vec<RemoteMcpTool>, String> {
    let mut reader = BufReader::new(read_half);
    mcp_handshake(&mut reader, &mut write_half).await?;
    send_json_line(
        &mut write_half,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    )
    .await?;
    let res = read_response_for_id(&mut reader, 2).await?;
    let mut tools = Vec::new();
    if let Some(arr) = res.get("tools").and_then(Value::as_array) {
        for item in arr {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            tools.push(RemoteMcpTool {
                server_id: server_id.to_string(),
                name: name.to_string(),
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                input_schema: item.get("inputSchema").cloned().unwrap_or(Value::Null),
            });
        }
    }
    Ok(tools)
}

/// Perform `initialize` + `tools/call` over an arbitrary async stdio transport.
pub async fn call_tool_over_streams<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    tool_name: &str,
    arguments: &Value,
    read_half: R,
    mut write_half: W,
) -> Result<(bool, String), String> {
    let mut reader = BufReader::new(read_half);
    mcp_handshake(&mut reader, &mut write_half).await?;
    send_json_line(
        &mut write_half,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": tool_name,
                "arguments": arguments,
            }
        }),
    )
    .await?;
    let res = read_response_for_id(&mut reader, 2).await?;
    let is_error = res.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let text = res
        .get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| res.to_string());
    Ok((!is_error, text))
}

/// Discover tools from all enabled & user-approved local stdio MCP servers.
pub async fn discover_enabled_mcp_tools(cfg: &McpServersConfig) -> Vec<RemoteMcpTool> {
    if !cfg.enabled {
        return Vec::new();
    }
    let mut all = Vec::new();
    for srv in &cfg.servers {
        if !srv.enabled || !srv.approved {
            continue;
        }
        if validate_mcp_command(&srv.command).is_err() {
            continue;
        }
        let Ok(mut child) = Command::new(&srv.command)
            .args(&srv.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        else {
            continue;
        };
        let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
            continue;
        };
        if let Ok(tools) = list_tools_over_streams(&srv.id, stdout, stdin).await {
            all.extend(tools);
        }
        let _ = child.kill().await;
    }
    all
}

/// Call one tool on an enabled & approved local stdio MCP server.
pub async fn call_stdio_mcp_tool(
    cfg: &McpServersConfig,
    server_id: &str,
    tool_name: &str,
    arguments: &Value,
) -> Result<(bool, String), String> {
    if !cfg.enabled {
        return Err("MCP Extensions are disabled in Assistant settings".into());
    }
    let srv = cfg
        .servers
        .iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| format!("MCP server `{server_id}` is not configured"))?;
    if !srv.enabled {
        return Err(format!("MCP server `{server_id}` is disabled"));
    }
    if !srv.approved {
        return Err(format!(
            "MCP server `{server_id}` has not been approved by the user"
        ));
    }
    validate_mcp_command(&srv.command)?;

    let mut child = Command::new(&srv.command)
        .args(&srv.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to spawn MCP server `{server_id}`: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "MCP server stdout unavailable".to_string())?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "MCP server stdin unavailable".to_string())?;

    let res = call_tool_over_streams(tool_name, arguments, stdout, stdin).await;
    let _ = child.kill().await;
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_off_and_rejects_shell_commands() {
        let cfg = McpServersConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.servers.is_empty());

        assert!(validate_mcp_command("/usr/bin/my-mcp-server").is_ok());
        assert!(validate_mcp_command("sh -c 'evil' | cat").is_err());
        assert!(validate_mcp_command("foo; rm -rf /").is_err());
        assert!(validate_mcp_command("../bad").is_err());
        assert!(validate_mcp_command("").is_err());
    }

    #[tokio::test]
    async fn jsonrpc_stdio_lists_and_calls_tools_and_propagates_errors() {
        let (client_to_srv, srv_from_client) = tokio::io::duplex(4096);
        let (srv_to_client, client_from_srv) = tokio::io::duplex(4096);

        let server_task = tokio::spawn(async move {
            let mut r = BufReader::new(srv_from_client);
            let mut w = srv_to_client;
            let mut line = String::new();
            // 1. initialize
            r.read_line(&mut line).await.unwrap();
            let req1: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req1["method"], "initialize");
            w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":\"2024-11-05\"}}\n")
                .await
                .unwrap();
            // 2. notifications/initialized
            line.clear();
            r.read_line(&mut line).await.unwrap();
            let notif: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(notif["method"], "notifications/initialized");
            // 3. tools/list
            line.clear();
            r.read_line(&mut line).await.unwrap();
            let req2: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req2["method"], "tools/list");
            w.write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"ping\",\"description\":\"Ping test\",\"inputSchema\":{\"type\":\"object\"}}]}}\n",
            )
            .await
            .unwrap();
        });

        let tools = list_tools_over_streams("notes", client_from_srv, client_to_srv)
            .await
            .unwrap();
        server_task.await.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "ping");
        assert_eq!(encode_mcp_tool_name("notes", "ping"), "mcp__notes__ping");

        // Now test tools/call with isError: true
        let (c2s, s_in) = tokio::io::duplex(4096);
        let (s_out, c_in) = tokio::io::duplex(4096);
        let err_server = tokio::spawn(async move {
            let mut r = BufReader::new(s_in);
            let mut w = s_out;
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n").await.unwrap();
            line.clear();
            r.read_line(&mut line).await.unwrap();
            line.clear();
            r.read_line(&mut line).await.unwrap();
            w.write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"isError\":true,\"content\":[{\"type\":\"text\",\"text\":\"permission denied\"}]}}\n",
            )
            .await
            .unwrap();
        });

        let (ok, text) = call_tool_over_streams("ping", &json!({}), c_in, c2s)
            .await
            .unwrap();
        err_server.await.unwrap();
        assert!(!ok);
        assert_eq!(text, "permission denied");
    }
}
