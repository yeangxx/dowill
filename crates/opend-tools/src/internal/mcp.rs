use super::*;

pub(super) async fn load_mcp_servers(
    root: &Path,
) -> ToolsResult<BTreeMap<String, LoadedMcpServer>> {
    let path = root.join(".opend").join("mcp.json");
    let mut servers = BTreeMap::new();
    if !path.exists() {
        return Ok(servers);
    }
    let text = fs::read_to_string(&path)?;
    let config = serde_json::from_str::<McpAdapterConfig>(&text).map_err(|source| {
        ToolsError::McpConfig {
            path: path.display().to_string(),
            message: source.to_string(),
        }
    })?;
    for server in config.servers {
        if server.name.trim().is_empty() || server.command.trim().is_empty() {
            return Err(ToolsError::McpConfig {
                path: path.display().to_string(),
                message: "mcp server name and command are required".to_owned(),
            });
        }
        match list_mcp_tools(&server, root).await {
            Ok(tools) => {
                append_mcp_log(
                    root,
                    &server.name,
                    &format!("loaded {} tool(s)", tools.len()),
                );
                servers.insert(
                    server.name.clone(),
                    LoadedMcpServer {
                        config: server,
                        tools,
                    },
                );
            }
            Err(error) => {
                append_mcp_log(root, &server.name, &format!("load failed: {error}"));
                return Err(error);
            }
        }
    }
    Ok(servers)
}

pub(super) async fn list_mcp_tools(
    server: &McpServerConfig,
    root: &Path,
) -> ToolsResult<BTreeMap<String, ToolDefinition>> {
    let result = run_mcp_request(server, root, "tools/list", json!({})).await?;
    let mut definitions = BTreeMap::new();
    let Some(items) = result.get("tools").and_then(Value::as_array) else {
        return Ok(definitions);
    };
    for item in items {
        let Some(raw_name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let name = format!("mcp.{}.{}", server.name, raw_name);
        definitions.insert(
            name.clone(),
            ToolDefinition {
                name,
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("MCP tool")
                    .to_owned(),
                parameters_schema: item
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object"})),
                permission_level: PermissionLevel::Execute,
            },
        );
    }
    Ok(definitions)
}

pub(super) async fn call_mcp_tool(
    server: &McpServerConfig,
    tool_name: &str,
    arguments: Value,
    root: &Path,
) -> ToolResult {
    let params = json!({"name": tool_name, "arguments": arguments});
    match run_mcp_request(server, root, "tools/call", params).await {
        Ok(result) => {
            append_mcp_log(root, &server.name, &format!("called {tool_name}"));
            ToolResult {
                success: true,
                output: mcp_result_text(&result),
                error: None,
                metadata: json!({"provider": "mcp", "server": server.name, "tool": tool_name}),
                command: None,
                file_changes: Vec::new(),
            }
        }
        Err(error) => {
            append_mcp_log(
                root,
                &server.name,
                &format!("call {tool_name} failed: {error}"),
            );
            ToolResult::fail(error.to_string())
        }
    }
}

pub(super) async fn run_mcp_request(
    server: &McpServerConfig,
    root: &Path,
    method: &str,
    params: Value,
) -> ToolsResult<Value> {
    let mut command = Command::new(&server.command);
    command.args(&server.args);
    command.envs(&server.env);
    command.current_dir(root);
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::piped());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing stdin"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing stdout"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("missing stderr"))?;

    let response = async {
        write_mcp_message(
            &mut stdin,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "opend", "version": env!("CARGO_PKG_VERSION")}
                }
            }),
        )
        .await?;
        let _ = read_mcp_response(&mut stdout, 1).await?;
        write_mcp_message(
            &mut stdin,
            json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        )
        .await?;
        write_mcp_message(
            &mut stdin,
            json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}),
        )
        .await?;
        read_mcp_response(&mut stdout, 2).await
    }
    .await;
    let _ = stdin.shutdown().await;
    let _ = child.kill().await;
    let mut stderr_text = String::new();
    let _ = stderr.read_to_string(&mut stderr_text).await;
    if !stderr_text.trim().is_empty() {
        append_mcp_log(
            root,
            &server.name,
            &format!("stderr: {}", stderr_text.trim()),
        );
    }
    let response = response?;
    if let Some(error) = response.get("error") {
        return Err(ToolsError::McpConfig {
            path: server.name.clone(),
            message: error.to_string(),
        });
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

pub(super) async fn write_mcp_message<W>(stdin: &mut W, value: Value) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(&value)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    stdin.write_all(header.as_bytes()).await?;
    stdin.write_all(&body).await?;
    stdin.flush().await
}

pub(super) async fn read_mcp_response(
    stdout: &mut tokio::process::ChildStdout,
    id: u64,
) -> ToolsResult<Value> {
    read_mcp_response_with_timeout(stdout, id, Duration::from_secs(MCP_REQUEST_TIMEOUT_SECS)).await
}

pub(super) async fn read_mcp_response_with_timeout<R>(
    stdout: &mut R,
    id: u64,
    timeout: Duration,
) -> ToolsResult<Value>
where
    R: AsyncRead + Unpin,
{
    let response = time::timeout(timeout, async {
        loop {
            let value = read_mcp_message(stdout).await?;
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return Ok::<_, io::Error>(value);
            }
        }
    })
    .await
    .map_err(|_| ToolsError::McpConfig {
        path: "stdio".to_owned(),
        message: "MCP request timed out".to_owned(),
    })??;
    Ok(response)
}

pub(super) async fn read_mcp_message<R>(stdout: &mut R) -> io::Result<Value>
where
    R: AsyncRead + Unpin,
{
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    while !header.ends_with(b"\r\n\r\n") {
        stdout.read_exact(&mut byte).await?;
        header.push(byte[0]);
    }
    let header_text = String::from_utf8_lossy(&header);
    let content_length = header_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("Content-Length:")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0; content_length];
    stdout.read_exact(&mut body).await?;
    serde_json::from_slice(&body)
        .map_err(|source| io::Error::new(io::ErrorKind::InvalidData, source))
}

pub(super) fn parse_mcp_tool_name(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("mcp.")?;
    let (server, tool) = rest.split_once('.')?;
    Some((server, tool))
}

pub(super) fn mcp_result_text(result: &Value) -> String {
    if let Some(items) = result.get("content").and_then(Value::as_array) {
        let text = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            return text;
        }
    }
    result.to_string()
}
