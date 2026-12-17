//! Bounded MCP stdio frontend for the local IL2CPP bridge.
//! Game work is submitted as an acknowledged main-thread job, never inferred
//! from screenshots or from the success of merely queueing a Lua chunk.

mod catalog;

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

fn read_frame(reader: &mut impl BufRead) -> io::Result<Option<Result<String>>> {
    let mut bytes = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if bytes.is_empty() && !oversized {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let consumed = newline.map_or(available.len(), |at| at + 1);
        if !oversized {
            if bytes.len().saturating_add(consumed) > MAX_INPUT_BYTES + 1 {
                oversized = true;
                bytes.clear();
            } else {
                bytes.extend_from_slice(&available[..consumed]);
            }
        }
        reader.consume(consumed);
        if newline.is_some() {
            break;
        }
    }
    if oversized {
        return Ok(Some(Err(anyhow!("MCP input frame exceeds 1 MiB"))));
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    if bytes.len() > MAX_INPUT_BYTES {
        return Ok(Some(Err(anyhow!("MCP input frame exceeds 1 MiB"))));
    }
    Ok(Some(
        String::from_utf8(bytes).context("MCP frames must be UTF-8"),
    ))
}

fn send(writer: &mut impl Write, message: &Value) -> Result<()> {
    let encoded = serde_json::to_vec(message)?;
    if encoded.len() > MAX_OUTPUT_BYTES {
        bail!("MCP output exceeded its bounded frame limit");
    }
    writer.write_all(&encoded)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn result(id: &Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}
fn error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":bounded_error(&message.into())}})
}
fn bounded_error(message: &str) -> String {
    if message.len() <= 16384 {
        return message.to_owned();
    }
    let mut end = 16384;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [diagnostic truncated]", &message[..end])
}
fn valid_id(id: &Value) -> bool {
    id.is_string() || id.as_i64().is_some() || id.as_u64().is_some()
}
fn params<'a>(message: &'a Value, allowed: &[&str]) -> Result<&'a serde_json::Map<String, Value>> {
    let object = message.get("params").unwrap_or(&Value::Null);
    if object.is_null() {
        return Ok(empty_object());
    }
    let object = object.as_object().context("params must be an object")?;
    for key in object.keys() {
        if key != "_meta" && !allowed.contains(&key.as_str()) {
            bail!("Unknown parameter: {key}");
        }
    }
    Ok(object)
}
fn empty_object() -> &'static serde_json::Map<String, Value> {
    static EMPTY: std::sync::OnceLock<serde_json::Map<String, Value>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(serde_json::Map::new)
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

const RESOURCE_URIS: [&str; 4] = [
    "dtnext://capabilities",
    "dtnext://state",
    "dtnext://plugins",
    "dtnext://hotkeys",
];
fn resource_catalog() -> Value {
    json!({"resources":[
        {"uri":RESOURCE_URIS[0],"name":"capabilities","description":"Typed MCP tool catalog and protocol limits","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[1],"name":"game-state","description":"Current structured game state","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[2],"name":"plugins","description":"Managed plugin configuration and health","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[3],"name":"hotkeys","description":"Unified plugin shortcut definitions and values","mimeType":"application/json"}
    ]})
}
fn read_resource(
    uri: &str,
    transport: &dyn Transport,
    cancelled: Arc<AtomicBool>,
) -> Result<Value> {
    let value = if uri == RESOURCE_URIS[0] {
        json!({"protocolVersions":PROTOCOLS,"limits":{"inputBytes":MAX_INPUT_BYTES,"resultBytes":MAX_RESULT_BYTES,"concurrentCalls":MAX_ACTIVE},"tools":tool_catalog()["tools"]})
    } else {
        let command = match uri {
            "dtnext://state" => "game_state",
            "dtnext://plugins" => "plugin_list",
            "dtnext://hotkeys" => "hotkey_list",
            _ => bail!("Unknown resource"),
        };
        call_automation(
            command,
            json!({}),
            transport,
            &CallContext::new(Duration::from_secs(15), cancelled),
        )?
    };
    let text = serde_json::to_string(&value)?;
    if text.len() > MAX_RESULT_BYTES {
        bail!("Resource exceeds 1 MiB; narrow the underlying query");
    }
    Ok(json!({"contents":[{"uri":uri,"mimeType":"application/json","text":text}]}))
}

struct CallContext {
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
}
impl CallContext {
    fn new(timeout: Duration, cancelled: Arc<AtomicBool>) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            cancelled,
        }
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            bail!("Request cancelled; operations already started are not rolled back");
        }
        if Instant::now() >= self.deadline {
            bail!("MCP call deadline expired; operations already started are not rolled back");
        }
        Ok(())
    }
    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    fn io_timeout(&self) -> Duration {
        self.remaining()
            .min(Duration::from_millis(500))
            .max(Duration::from_millis(1))
    }
    fn pause(&self, duration: Duration) -> Result<()> {
        let until = (Instant::now() + duration).min(self.deadline);
        while Instant::now() < until {
            self.check()?;
            thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(10)),
            );
        }
        self.check()
    }
}
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
fn client_token() -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "mcp:{}:{time:x}:{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    )
}
fn native_request(
    transport: &dyn Transport,
    mut request: Value,
    context: &CallContext,
) -> Result<Value> {
    context.check()?;
    request["id"] = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed).into();
    transport.exchange(&request, context.io_timeout()).context("Native bridge exchange failed; a native operation already accepted may still complete. No automatic retry was attempted")
}
fn cancel_job(transport: &dyn Transport, token: &str) -> Option<Value> {
    transport
        .exchange(
            &json!({"op":"automation","name":"cancel","args":[{"clientToken":token}]}),
            Duration::from_millis(350),
        )
        .ok()
}

#[derive(Debug)]
struct JobFailure(Value);
impl fmt::Display for JobFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Automation {}: {}",
            self.0["state"].as_str().unwrap_or("failed"),
            self.0["error"]
                .as_str()
                .unwrap_or("operation did not complete")
        )
    }
}
impl std::error::Error for JobFailure {}

fn call_automation(
    command: &str,
    parameters: Value,
    transport: &dyn Transport,
    context: &CallContext,
) -> Result<Value> {
    context.check()?;
    let token = client_token();
    let timeout = context.remaining().as_millis().clamp(1, 60000) as u64;
    let submitted = native_request(
        transport,
        json!({"op":"automation","name":"submit","args":[{"command":command,"params":parameters,"timeoutMs":timeout,"clientToken":token}]}),
        context,
    );
    let mut state = match submitted {
        Ok(value) => value,
        Err(err) => {
            let cancellation = cancel_job(transport, &token);
            return Err(anyhow!("Automation submission failed: {err:#}; cancellation status: {}. No automatic retry was attempted.",cancellation.unwrap_or_else(||json!({"state":"unknown","sideEffectsMayHaveOccurred":true}))));
        }
    };
    loop {
        if let Err(err) = context.check() {
            let mut cancellation = cancel_job(transport, &token).unwrap_or(state);
            cancellation["error"] = err.to_string().into();
            return Err(JobFailure(cancellation).into());
        }
        match state["state"].as_str() {
            Some("completed") => {
                return state
                    .get("result")
                    .cloned()
                    .context("Completed automation job has no structured result")
            }
            Some("error" | "cancelled" | "timed_out") => return Err(JobFailure(state).into()),
            Some("pending" | "running") => {}
            _ => {
                let _ = cancel_job(transport, &token);
                bail!("Bridge returned an invalid automation job state: {state}");
            }
        }
        if let Err(err) = context.pause(Duration::from_millis(35)) {
            let mut cancellation = cancel_job(transport, &token).unwrap_or(state);
            cancellation["error"] = err.to_string().into();
            return Err(JobFailure(cancellation).into());
        }
        state = match native_request(
            transport,
            json!({"op":"automation","name":"status","args":[{"clientToken":token}]}),
            context,
        ) {
            Ok(value) => value,
            Err(err) => {
                let cancellation = cancel_job(transport, &token);
                bail!(
                    "Automation status failed: {err:#}; cancellation status: {}",
                    cancellation.unwrap_or_else(
                        || json!({"state":"unknown","sideEffectsMayHaveOccurred":true})
                    )
                );
            }
        };
    }
}

/// Execute one bounded command on the local client's main thread. The
/// transport receipt acknowledges the command, not the battle result.
pub fn client_solver_command(pipe: &str, params: Value) -> Result<Value> {
    let transport = PipeTransport(pipe.to_owned());
    let cancelled = Arc::new(AtomicBool::new(false));
    let context = CallContext::new(Duration::from_secs(10), cancelled);
    call_automation("client_solver_probe", params, &transport, &context)
}

fn run_tool(
    tool: &Tool,
    mut arguments: Value,
    transport: &dyn Transport,
    cancelled: Arc<AtomicBool>,
) -> Result<Value> {
    if !tool.player_allowed(&arguments) {
        bail!("此入口仅允许读取或预览。请通过 task_catalog → task_propose 生成草案，由玩家在本机工具箱确认。");
    }
    let timeout = arguments["timeout_ms"].as_u64().unwrap_or(15000);
    arguments
        .as_object_mut()
        .context("Tool arguments must be an object")?
        .remove("timeout_ms");
    let context = CallContext::new(Duration::from_millis(timeout), cancelled);
    match tool.route {
        Route::Automation(command) => call_automation(command, arguments, transport, &context),
        Route::Wait => {
            let interval = arguments["interval_ms"].as_u64().unwrap_or(100);
            arguments.as_object_mut().unwrap().remove("interval_ms");
            let mut checks = 0u64;
            loop {
                let remaining = context.remaining();
                if remaining.is_zero() {
                    return Ok(json!({"pass":false,"timedOut":true,"checks":checks,"items":[]}));
                }
                let one_check = CallContext {
                    deadline: context.deadline,
                    cancelled: context.cancelled.clone(),
                };
                let queried = call_automation("ui_check", arguments.clone(), transport, &one_check);
                let mut value = match queried {
                    Ok(value) => value,
                    Err(err)
                        if context.remaining().is_zero()
                            && !context.cancelled.load(Ordering::Acquire) =>
                    {
                        return Ok(
                            json!({"pass":false,"timedOut":true,"checks":checks,"error":err.to_string(),"items":[]}),
                        );
                    }
                    Err(err) => return Err(err),
                };
                checks += 1;
                if value["pass"] == true {
                    value["timedOut"] = false.into();
                    value["checks"] = checks.into();
                    return Ok(value);
                }
                if context.remaining() <= Duration::from_millis(interval) {
                    let _ = context.pause(context.remaining());
                    context
                        .cancelled
                        .load(Ordering::Acquire)
                        .then(|| anyhow!("Request cancelled"))
                        .map_or(Ok(()), Err)?;
                    value["timedOut"] = true.into();
                    value["checks"] = checks.into();
                    return Ok(value);
                }
                context.pause(Duration::from_millis(interval))?;
            }
        }
        Route::Raw => native_request(transport, arguments["request"].clone(), &context),
        Route::Bridge(op) => {
            let mut request = arguments;
            request["op"] = op.into();
            match op {
                "string_new" | "hook_method" => {
                    let text = request
                        .as_object_mut()
                        .unwrap()
                        .remove("text")
                        .unwrap_or(Value::Null);
                    request["name"] = text;
                }
                "events" => {
                    if let Some(plugin) = request.as_object_mut().unwrap().remove("plugin") {
                        request["name"] = plugin;
                    }
                }
                "network" => {
                    let action = request
                        .as_object_mut()
                        .unwrap()
                        .remove("action")
                        .unwrap_or_else(|| "status".into());
                    let payload = request
                        .as_object_mut()
                        .unwrap()
                        .remove("payload")
                        .unwrap_or_else(|| json!({}));
                    request["name"] = action;
                    request["args"] = json!([payload]);
                }
                "invoke" => {
                    if request.get("argc").is_none() {
                        request["argc"] = request["args"].as_array().map_or(0, Vec::len).into();
                    }
                }
                _ => {}
            }
            native_request(transport, request, &context)
        }
    }
}

fn tool_response(outcome: Result<Value>) -> Value {
    match outcome {
        Ok(value) => {
            let encoded = match serde_json::to_string(&value) {
                Ok(encoded) => encoded,
                Err(err) => return tool_response(Err(err.into())),
            };
            if encoded.len() > MAX_RESULT_BYTES {
                return tool_response(Err(anyhow!("Tool result exceeds 1 MiB; narrow the query rather than relying on truncated state")));
            }
            let structured = if value.is_object() {
                value
            } else {
                json!({"value":value})
            };
            json!({"content":[{"type":"text","text":encoded}],"structuredContent":structured,"isError":false})
        }
        Err(err) => {
            let message = bounded_error(&format!("{err:#}"));
            let mut structured = json!({"error":message});
            if let Some(job) = err.downcast_ref::<JobFailure>() {
                structured["job"] = job.0.clone();
            }
            json!({"content":[{"type":"text","text":message}],"structuredContent":structured,"isError":true})
        }
    }
}

fn validate_arguments(value: &Value, schema: &Value) -> Result<()> {
    let mut nodes = 0usize;
    bound_json(value, 0, &mut nodes)?;
    validate(value, schema, "arguments")
}
fn bound_json(value: &Value, depth: usize, nodes: &mut usize) -> Result<()> {
    *nodes += 1;
    if depth > 40 || *nodes > 65536 {
        bail!("Arguments exceed JSON depth/node limits");
    }
    match value {
        Value::Array(values) => {
            for value in values {
                bound_json(value, depth + 1, nodes)?;
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                bound_json(value, depth + 1, nodes)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn validate(value: &Value, schema: &Value, path: &str) -> Result<()> {
    if let Some(choices) = schema["anyOf"].as_array() {
        if choices
            .iter()
            .any(|choice| validate(value, choice, path).is_ok())
        {
            return Ok(());
        }
        bail!("{path} has an unsupported value or type");
    }
    if let Some(kind) = schema["type"].as_str() {
        let valid = match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "number" => value.is_number(),
            _ => false,
        };
        if !valid {
            bail!("{path} must be {kind}");
        }
    }
    if let Some(values) = schema["enum"].as_array() {
        if !values.contains(value) {
            bail!("{path} is not an allowed value");
        }
    }
    if let Some(string) = value.as_str() {
        let length = string.chars().count() as u64;
        if schema["minLength"].as_u64().is_some_and(|min| length < min)
            || schema["maxLength"].as_u64().is_some_and(|max| length > max)
            || schema["x-maxBytes"]
                .as_u64()
                .is_some_and(|max| string.len() as u64 > max)
        {
            bail!("{path} exceeds its string length limits");
        }
        if schema["x-pointer"] == true
            && string
                .strip_prefix("0x")
                .or_else(|| string.strip_prefix("0X"))
                .is_none_or(|hex| u64::from_str_radix(hex, 16).is_err())
        {
            bail!("{path} must be a hexadecimal pointer with a 0x prefix");
        }
        if schema["x-tagId"] == true
            && (!string.bytes().all(|byte| byte.is_ascii_digit())
                || !string
                    .parse::<u32>()
                    .is_ok_and(|value| (1..=2147483647).contains(&value)))
        {
            bail!("{path} must be a positive recruitment tag ID");
        }
    }
    if let Some(number) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|min| number < min)
            || schema["maximum"].as_f64().is_some_and(|max| number > max)
        {
            bail!("{path} is outside its numeric range");
        }
    }
    if let Some(values) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|min| (values.len() as u64) < min)
            || schema["maxItems"]
                .as_u64()
                .is_some_and(|max| values.len() as u64 > max)
        {
            bail!("{path} has an invalid number of items");
        }
        if let Some(item) = schema.get("items") {
            for (index, value) in values.iter().enumerate() {
                validate(value, item, &format!("{path}[{index}]"))?;
            }
        }
    }
    if let Some(values) = value.as_object() {
        if let Some(dependencies) = schema["dependentRequired"].as_object() {
            for (key, required) in dependencies {
                if values.contains_key(key) {
                    for dependency in required
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if !values.contains_key(dependency) {
                            bail!("{path}.{key} requires {dependency}");
                        }
                    }
                }
            }
        }
        if let Some(required) = schema["required"].as_array() {
            for key in required.iter().filter_map(Value::as_str) {
                if !values.contains_key(key) {
                    bail!("{path} is missing {key}");
                }
            }
        }
        for (key, value) in values {
            if let Some(child) = schema["properties"].get(key) {
                validate(value, child, &format!("{path}.{key}"))?;
            } else if schema["additionalProperties"] == false {
                bail!("Unknown parameter: {path}.{key}");
            }
        }
    }
    Ok(())
}
