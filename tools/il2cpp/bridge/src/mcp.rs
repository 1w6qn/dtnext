//! Bounded MCP stdio frontend for the local IL2CPP bridge.
//! Game work is submitted as an acknowledged main-thread job, never inferred
//! from screenshots or from the success of merely queueing a Lua chunk.

mod catalog;
mod jobs;
mod protocol;
mod resources;
mod tools;
mod validation;

use protocol::{error, params, read_frame, result, send, valid_id};
use resources::{read_resource, resource_catalog, RESOURCE_URIS};
use tools::{run_tool, tool_response};
pub use tools::client_solver_command;
use validation::validate_arguments;

use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use catalog::{Route, Tool};

const MAX_INPUT_BYTES: usize = 1024 * 1024;
const MAX_RESULT_BYTES: usize = 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 3 * 1024 * 1024;
const MAX_ACTIVE: usize = 4;
const LATEST_PROTOCOL: &str = "2025-11-25";
const PROTOCOLS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// The discoverable, typed tool surface; listing does not require a running game.
pub fn tool_catalog() -> Value {
    json!({"tools":catalog::specs().iter().map(Tool::json).collect::<Vec<_>>()})
}

/// Start the MCP stdio transport. stdout contains protocol frames only.
pub fn serve_stdio(pipe_name: &str) -> Result<()> {
    serve(
        io::stdin(),
        io::stdout(),
        Arc::new(PipeTransport(pipe_name.to_owned())),
    )
}

trait Transport: Send + Sync + 'static {
    fn exchange(&self, request: &Value, timeout: Duration) -> Result<Value>;
}

struct PipeTransport(String);
impl Transport for PipeTransport {
    fn exchange(&self, request: &Value, timeout: Duration) -> Result<Value> {
        let response = crate::pipe::exchange_json_timeout(&self.0, &request.to_string(), timeout)?;
        if response["ok"] != true {
            bail!(
                "{}",
                response["error"]
                    .as_str()
                    .unwrap_or("Bridge returned an invalid error response")
            );
        }
        response
            .get("data")
            .cloned()
            .context("Bridge response is missing data")
    }
}

enum Event {
    Line(String),
    FramingError(String),
    ReadError(String),
    Eof,
    Done { id: Value, response: Value },
}

struct ActiveCall {
    cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl Drop for ActiveCall {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

fn serve<R: Read + Send + 'static, W: Write>(
    reader: R,
    mut writer: W,
    transport: Arc<dyn Transport>,
) -> Result<()> {
    let (sender, receiver) = mpsc::sync_channel::<Event>(64);
    let input_sender = sender.clone();
    thread::Builder::new()
        .name("dtnext-mcp-input".into())
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            loop {
                let event = match read_frame(&mut reader) {
                    Ok(Some(Ok(line))) => Event::Line(line),
                    Ok(Some(Err(err))) => Event::FramingError(err.to_string()),
                    Ok(None) => {
                        let _ = input_sender.send(Event::Eof);
                        break;
                    }
                    Err(err) => {
                        let _ = input_sender.send(Event::ReadError(err.to_string()));
                        break;
                    }
                };
                if input_sender.send(event).is_err() {
                    break;
                }
            }
        })?;
    let specs = Arc::new(catalog::specs());
    let mut active = HashMap::<String, ActiveCall>::new();
    let mut initialized = false;
    let mut ready = false;
    while let Ok(event) = receiver.recv() {
        let line = match event {
            Event::Eof => break,
            Event::ReadError(message) => return Err(anyhow!("MCP stdin: {message}")),
            Event::FramingError(message) => {
                send(&mut writer, &error(&Value::Null, -32700, message))?;
                continue;
            }
            Event::Done { id, response } => {
                if let Some(mut call) = active.remove(&id.to_string()) {
                    if !call.cancelled.load(Ordering::Acquire) {
                        send(&mut writer, &response)?;
                    }
                    if let Some(thread) = call.thread.take() {
                        let _ = thread.join();
                    }
                }
                continue;
            }
            Event::Line(line) => line,
        };
        let message: Value = match dtnext_json::from_str(&line) {
            Ok(value) => value,
            Err(err) => {
                send(
                    &mut writer,
                    &error(&Value::Null, -32700, format!("Invalid JSON: {err}")),
                )?;
                continue;
            }
        };
        let id = message.get("id").cloned();
        let response_id = id
            .as_ref()
            .filter(|id| valid_id(id))
            .cloned()
            .unwrap_or(Value::Null);
        if !message.is_object()
            || message["jsonrpc"] != "2.0"
            || !message["method"].is_string()
            || id.as_ref().is_some_and(|id| !valid_id(id))
            || message.get("result").is_some()
            || message.get("error").is_some()
        {
            send(
                &mut writer,
                &error(&response_id, -32600, "Invalid JSON-RPC request"),
            )?;
            continue;
        }
        let method = message["method"].as_str().unwrap();
        if id.is_none() {
            match method {
                "notifications/initialized" if initialized => {
                    ready = true;
                }
                "notifications/cancelled" => {
                    if let Ok(parameters) = params(&message, &["requestId", "reason"]) {
                        if let Some(request_id) =
                            parameters.get("requestId").filter(|id| valid_id(id))
                        {
                            if let Some(call) = active.get(&request_id.to_string()) {
                                call.cancelled.store(true, Ordering::Release);
                            }
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let id = id.unwrap();
        if active.contains_key(&id.to_string()) {
            send(
                &mut writer,
                &error(&id, -32600, "Request ID is already in flight"),
            )?;
            continue;
        }
        if method == "ping" {
            match params(&message, &[]) {
                Ok(_) => send(&mut writer, &result(&id, json!({})))?,
                Err(err) => send(&mut writer, &error(&id, -32602, err.to_string()))?,
            }
            continue;
        }
        if method == "initialize" {
            if initialized {
                send(
                    &mut writer,
                    &error(&id, -32600, "Session is already initialized"),
                )?;
                continue;
            }
            let parameters =
                match params(&message, &["protocolVersion", "capabilities", "clientInfo"]) {
                    Ok(value) => value,
                    Err(err) => {
                        send(&mut writer, &error(&id, -32602, err.to_string()))?;
                        continue;
                    }
                };
            let Some(version) = parameters.get("protocolVersion").and_then(Value::as_str) else {
                send(
                    &mut writer,
                    &error(&id, -32602, "initialize requires protocolVersion"),
                )?;
                continue;
            };
            if !parameters.get("capabilities").is_some_and(Value::is_object)
                || !parameters.get("clientInfo").is_some_and(Value::is_object)
            {
                send(
                    &mut writer,
                    &error(
                        &id,
                        -32602,
                        "initialize requires capabilities and clientInfo objects",
                    ),
                )?;
                continue;
            }
            initialized = true;
            send(
                &mut writer,
                &result(
                    &id,
                    json!({"protocolVersion":if PROTOCOLS.contains(&version){version}else{LATEST_PROTOCOL},
                "capabilities":{"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":false}},
                "serverInfo":{"name":"dtnext-il2cpp-bridge","version":env!("CARGO_PKG_VERSION")},
                "instructions":"Use structured game/plugin/UI queries and assertions. All automation runs on the Unity thread. Importing MAA data never starts gameplay; explicit start and native mutating tools can change game state. Cancellation prevents pending work but does not undo operations already started."}),
                ),
            )?;
            continue;
        }
        if !ready {
            send(
                &mut writer,
                &error(
                    &id,
                    -32002,
                    "Complete initialize and notifications/initialized before using this method",
                ),
            )?;
            continue;
        }
        if matches!(
            method,
            "tools/list" | "resources/list" | "resources/templates/list"
        ) {
            let parameters = match params(&message, &["cursor"]) {
                Ok(value) => value,
                Err(err) => {
                    send(&mut writer, &error(&id, -32602, err.to_string()))?;
                    continue;
                }
            };
            if parameters.contains_key("cursor") {
                send(
                    &mut writer,
                    &error(&id, -32602, "This fixed catalog has no pagination cursor"),
                )?;
                continue;
            }
            let value = if method == "tools/list" {
                json!({"tools":specs.iter().map(Tool::json).collect::<Vec<_>>()})
            } else if method == "resources/list" {
                resource_catalog()
            } else {
                json!({"resourceTemplates":[]})
            };
            send(&mut writer, &result(&id, value))?;
            continue;
        }
        let work = match method {
            "tools/call" => {
                let parameters = match params(&message, &["name", "arguments"]) {
                    Ok(value) => value,
                    Err(err) => {
                        send(&mut writer, &error(&id, -32602, err.to_string()))?;
                        continue;
                    }
                };
                let Some(name) = parameters.get("name").and_then(Value::as_str) else {
                    send(&mut writer, &error(&id, -32602, "tools/call requires name"))?;
                    continue;
                };
                let Some(index) = specs.iter().position(|spec| spec.name == name) else {
                    send(
                        &mut writer,
                        &error(&id, -32602, format!("Unknown tool: {name}")),
                    )?;
                    continue;
                };
                let arguments = parameters
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if let Err(err) = validate_arguments(&arguments, &specs[index].schema) {
                    send(&mut writer, &error(&id, -32602, err.to_string()))?;
                    continue;
                }
                Work::Tool { index, arguments }
            }
            "resources/read" => {
                let parameters = match params(&message, &["uri"]) {
                    Ok(value) => value,
                    Err(err) => {
                        send(&mut writer, &error(&id, -32602, err.to_string()))?;
                        continue;
                    }
                };
                let Some(uri) = parameters.get("uri").and_then(Value::as_str) else {
                    send(
                        &mut writer,
                        &error(&id, -32602, "resources/read requires uri"),
                    )?;
                    continue;
                };
                if !RESOURCE_URIS.contains(&uri) {
                    send(
                        &mut writer,
                        &error(&id, -32002, format!("Unknown resource: {uri}")),
                    )?;
                    continue;
                }
                Work::Resource {
                    uri: uri.to_owned(),
                }
            }
            _ => {
                send(
                    &mut writer,
                    &error(&id, -32601, format!("Unknown method: {method}")),
                )?;
                continue;
            }
        };
        if active.len() >= MAX_ACTIVE {
            send(
                &mut writer,
                &error(
                    &id,
                    -32000,
                    "MCP call limit reached; at most four operations may be in flight",
                ),
            )?;
            continue;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = cancelled.clone();
        let bridge = transport.clone();
        let catalog = specs.clone();
        let output = sender.clone();
        let request_id = id.clone();
        let thread = thread::Builder::new()
            .name("dtnext-mcp-call".into())
            .spawn(move || {
                let response =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match work {
                        Work::Tool { index, arguments } => {
                            let value =
                                run_tool(&catalog[index], arguments, bridge.as_ref(), cancel);
                            result(&request_id, tool_response(value))
                        }
                        Work::Resource { uri } => {
                            let value = read_resource(&uri, bridge.as_ref(), cancel);
                            match value {
                                Ok(value) => result(&request_id, value),
                                Err(err) => error(
                                    &request_id,
                                    -32603,
                                    format!("Resource read failed: {err:#}"),
                                ),
                            }
                        }
                    }))
                    .unwrap_or_else(|_| error(&request_id, -32603, "MCP operation panicked"));
                let _ = output.send(Event::Done {
                    id: request_id,
                    response,
                });
            })?;
        active.insert(
            id.to_string(),
            ActiveCall {
                cancelled,
                thread: Some(thread),
            },
        );
    }
    // EOF cancels pending work. Bounded pipe I/O means workers normally release
    // within one exchange; never keep a closed MCP session alive for a 60s job.
    for call in active.values() {
        call.cancelled.store(true, Ordering::Release);
    }
    let shutdown = Instant::now() + Duration::from_millis(1500);
    while !active.is_empty() && Instant::now() < shutdown {
        if let Ok(Event::Done { id, .. }) = receiver.recv_timeout(Duration::from_millis(25)) {
            if let Some(mut call) = active.remove(&id.to_string()) {
                if let Some(thread) = call.thread.take() {
                    let _ = thread.join();
                }
            }
        }
    }
    Ok(())
}

enum Work {
    Tool { index: usize, arguments: Value },
    Resource { uri: String },
}
