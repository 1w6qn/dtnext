//! Bounded process-local HTTP and TCP observations. Filesystem work happens only
//! on export. HTTP credentials are redacted; binary TCP payloads require opt-in.
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

const REDACTED: &str = "<REDACTED>";
const TIMEOUT_MS: u64 = 60_000;
const MAX_URL: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 32 * 1024;
pub(crate) const FULL_HTTP_LIMIT: usize = 4 * 1024 * 1024;
const MAX_RETAINED_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;
static STORE: OnceLock<Arc<Mutex<Store>>> = OnceLock::new();

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    #[serde(skip_serializing_if = "Option::is_none")]
    body_scope: Option<&'static str>,
    headers: BTreeMap<String, String>,
    body: Option<String>,
    body_bytes: u64,
    body_bytes_known: bool,
    body_truncated: bool,
    body_captured: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TcpObservation {
    connection_id: String,
    event: String,
    direction: String,
    source: String,
    stage: String,
    local_endpoint: String,
    remote_endpoint: String,
    byte_length: u64,
    payload_hex: Option<String>,
    payload_captured: bool,
    payload_truncated: bool,
    message_type: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    seq: u64,
    updated_seq: u64,
    id: String,
    kind: &'static str,
    url: String,
    method: String,
    transport: String,
    timing: String,
    started_at_ms: u64,
    ended_at_ms: Option<u64>,
    duration_ms: Option<u64>,
    status: Option<i64>,
    state: String,
    error: Option<String>,
    request: Message,
    response: Message,
    #[serde(skip_serializing_if = "Option::is_none")]
    tcp: Option<TcpObservation>,
}
#[derive(Clone, Default, Serialize)]
struct Export {
    busy: bool,
    path: Option<String>,
    error: Option<String>,
}
struct Store {
    enabled: bool,
    capacity: usize,
    capture_bodies: bool,
    full_http_bodies: bool,
    capture_tcp: bool,
    capture_tcp_payloads: bool,
    body_limit_kb: usize,
    adapters: Vec<String>,
    entries: VecDeque<Entry>,
    seq: u64,
    total: u64,
    completed: u64,
    failed: u64,
    dropped: u64,
    http_total: u64,
    tcp_total: u64,
    tcp_errors: u64,
    tcp_sent_bytes: u64,
    tcp_received_bytes: u64,
    export: Export,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            enabled: false,
            capacity: 200,
            capture_bodies: false,
            full_http_bodies: false,
            capture_tcp: true,
            capture_tcp_payloads: false,
            body_limit_kb: 16,
            adapters: Vec::new(),
            entries: VecDeque::new(),
            seq: 0,
            total: 0,
            completed: 0,
            failed: 0,
            dropped: 0,
            http_total: 0,
            tcp_total: 0,
            tcp_errors: 0,
            tcp_sent_bytes: 0,
            tcp_received_bytes: 0,
            export: Export::default(),
        }
    }
}
impl Store {
    fn status(&self) -> Value {
        json!({
            "enabled":self.enabled,"capacity":self.capacity,
            "captureBodies":self.capture_bodies || self.full_http_bodies,
            "fullHttpBodies":self.full_http_bodies,"bodyLimitKb":self.body_limit_kb,
            "httpBodyLimitKb":self.http_body_limit()/1024,
            "captureTcp":self.capture_tcp,"captureTcpPayloads":self.capture_tcp_payloads,
            "adapters":self.adapters,
            "coverage":"Client HTTP and instrumented TCP application/stream observations; not link-layer PCAP. Unity responses are polled.",
            "total":self.total,"completed":self.completed,"failed":self.failed,
            "httpTotal":self.http_total,"tcpTotal":self.tcp_total,"tcpErrors":self.tcp_errors,
            "tcpSentBytes":self.tcp_sent_bytes,"tcpReceivedBytes":self.tcp_received_bytes,
            "pending":self.entries.iter().filter(|e|e.kind=="http" && e.state=="pending").count(),
            "retained":self.entries.len(),"dropped":self.dropped,"lastSeq":self.seq,
            "export":self.export
        })
    }
    fn finish(&mut self, index: usize, state: &str, error: Option<String>, at: u64) {
        self.seq = self.seq.saturating_add(1);
        let e = &mut self.entries[index];
        e.updated_seq = self.seq;
        e.ended_at_ms = Some(at);
        e.duration_ms = Some(at.saturating_sub(e.started_at_ms));
        e.state = state.into();
        e.error = error;
        if state == "complete" {
            self.completed += 1;
        } else {
            self.failed += 1;
        }
    }
    fn expire(&mut self, now: u64) {
        for index in 0..self.entries.len() {
            let e = &self.entries[index];
            if e.state == "pending" && now.saturating_sub(e.started_at_ms) >= TIMEOUT_MS {
                let at = e.started_at_ms.saturating_add(TIMEOUT_MS);
                self.finish(index, "timeout", Some("response timeout".into()), at);
            }
        }
    }
    fn http_body_limit(&self) -> usize {
        if self.full_http_bodies {
            FULL_HTTP_LIMIT
        } else {
            self.body_limit_kb * 1024
        }
    }
    fn trim(&mut self) {
        let mut bytes: usize = self.entries.iter().map(payload_bytes).sum();
        while self.entries.len() > self.capacity || bytes > MAX_RETAINED_PAYLOAD_BYTES {
            let Some(entry) = self.entries.pop_front() else {
                break;
            };
            bytes -= payload_bytes(&entry);
            self.dropped += 1;
        }
    }
    fn action(&mut self, action: &str, p: &Value, now: u64) -> Result<Value> {
        match action {
            "start" => {
                let capacity = integer_option(p, "capacity", self.capacity, 20, 500)?;
                let body_limit = integer_option(p, "bodyLimitKb", self.body_limit_kb, 1, 64)?;
                let capture = boolean_option(p, "captureBodies", self.capture_bodies)?;
                let full = boolean_option(p, "fullHttpBodies", self.full_http_bodies)?;
                let capture_tcp = boolean_option(p, "captureTcp", self.capture_tcp)?;
                let capture_tcp_payloads =
                    boolean_option(p, "captureTcpPayloads", self.capture_tcp_payloads)?;
                self.capacity = capacity;
                self.body_limit_kb = body_limit;
                self.capture_bodies = capture;
                self.full_http_bodies = full;
                self.capture_tcp = capture_tcp;
                self.capture_tcp_payloads = capture_tcp_payloads;
                self.adapters = p["adapters"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| {
                        matches!(
                            *s,
                            "BestHTTP" | "UnityWebRequest" | "TCP" | "HGSDK/QtNetwork"
                        )
                    })
                    .map(str::to_owned)
                    .collect();
                self.enabled = true;
                self.trim();
                Ok(self.status())
            }
            "stop" => {
                self.enabled = false;
                for i in 0..self.entries.len() {
                    if self.entries[i].state == "pending" {
                        self.finish(i, "stopped", Some("capture stopped".into()), now);
                    }
                }
                Ok(self.status())
            }
            "status" => {
                self.expire(now);
                Ok(self.status())
            }
            "request" => {
                if !self.enabled {
                    return Ok(json!({"accepted":false,"reason":"disabled"}));
                }
                let id = bounded_string(p, "id", 256)?;
                if self.entries.iter().any(|e| e.id == id) {
                    bail!("duplicate retained request id");
                }
                let raw_url = p["url"].as_str().context("request url is required")?;
                if dtnext_ops::gold::is_credential_path(raw_url) {
                    return Ok(json!({"accepted":false,"reason":"sensitive_route"}));
                }
                let url = if raw_url.len() > MAX_URL {
                    "[omitted: URL exceeds limit]".into()
                } else {
                    redact_url(raw_url)
                };
                let method = p["method"].as_str().unwrap_or("POST");
                if method.len() > 32
                    || !method.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
                {
                    bail!("invalid HTTP method");
                }
                let at = p["atMs"].as_u64().unwrap_or(now);
                let request = message(
                    p,
                    self.capture_bodies || self.full_http_bodies,
                    self.http_body_limit(),
                );
                self.seq = self.seq.saturating_add(1);
                let seq = self.seq;
                self.entries.push_back(Entry {
                    seq,
                    updated_seq: seq,
                    id,
                    kind: "http",
                    url,
                    method: method.to_ascii_uppercase(),
                    transport: match p["transport"].as_str() {
                        Some("besthttp") => "besthttp",
                        Some("unity") => "unity",
                        Some("hgsdk-qt") => "hgsdk-qt",
                        _ => "unknown",
                    }
                    .into(),
                    timing: "native-entries".into(),
                    started_at_ms: at,
                    ended_at_ms: None,
                    duration_ms: None,
                    status: None,
                    state: "pending".into(),
                    error: None,
                    request,
                    response: Message::default(),
                    tcp: None,
                });
                self.total = self.total.saturating_add(1);
                self.http_total = self.http_total.saturating_add(1);
                self.trim();
                Ok(json!({"accepted":true,"seq":seq}))
            }
            "tcp" => {
                if !self.enabled || !self.capture_tcp {
                    return Ok(
                        json!({"accepted":false,"reason":if self.enabled {"tcp_disabled"} else {"disabled"}}),
                    );
                }
                let id = bounded_string(p, "id", 256)?;
                if self.entries.iter().any(|e| e.id == id) {
                    bail!("duplicate retained observation id");
                }
                // Fully validate before mutating counters or retaining any bytes.
                let tcp = tcp_observation(p, self.capture_tcp_payloads, self.body_limit_kb * 1024)?;
                let at = p["atMs"].as_u64().unwrap_or(now);
                self.seq = self.seq.saturating_add(1);
                let seq = self.seq;
                if tcp.event == "data" {
                    if tcp.direction == "send" {
                        self.tcp_sent_bytes = self.tcp_sent_bytes.saturating_add(tcp.byte_length);
                    } else {
                        self.tcp_received_bytes =
                            self.tcp_received_bytes.saturating_add(tcp.byte_length);
                    }
                } else if tcp.event == "error" {
                    self.tcp_errors = self.tcp_errors.saturating_add(1);
                }
                self.entries.push_back(Entry {
                    seq,
                    updated_seq: seq,
                    id,
                    kind: "tcp",
                    url: String::new(),
                    method: String::new(),
                    transport: "tcp".into(),
                    timing: "native-entries".into(),
                    started_at_ms: at,
                    ended_at_ms: Some(at),
                    duration_ms: None,
                    status: None,
                    state: if tcp.event == "data" {
                        "captured"
                    } else {
                        &tcp.event
                    }
                    .into(),
                    error: (tcp.event == "error").then(|| "tcp error".into()),
                    request: Message::default(),
                    response: Message::default(),
                    tcp: Some(tcp),
                });
                self.total = self.total.saturating_add(1);
                self.tcp_total = self.tcp_total.saturating_add(1);
                self.trim();
                Ok(json!({"accepted":true,"seq":seq}))
            }
            "response" => {
                let id = bounded_string(p, "id", 256)?;
                let Some(index) = self
                    .entries
                    .iter()
                    .position(|e| e.kind == "http" && e.id == id && e.state == "pending")
                else {
                    return Ok(json!({"accepted":false,"reason":"unknown_or_finished"}));
                };
                let status = p["status"].as_i64().filter(|s| (100..=599).contains(s));
                let raw_error = p["error"].as_str().filter(|e| !e.is_empty());
                // Errors from a network runtime can embed URLs or response payloads.
                // Keep the category only; the structured response carries safe detail.
                let error = raw_error.map(|e| match e {
                    "response_unavailable"
                    | "Aborted"
                    | "TimedOut"
                    | "ConnectionTimedOut"
                    | "Error"
                    | "transport_error" => e.to_owned(),
                    _ => "network error".to_owned(),
                });
                let failed = error.is_some() || status.map_or(true, |s| s >= 400);
                let at = p["atMs"].as_u64().unwrap_or(now);
                self.entries[index].response = message(
                    p,
                    self.capture_bodies || self.full_http_bodies,
                    self.http_body_limit(),
                );
                self.entries[index].status = status;
                if p["timing"] == "observed-poll" {
                    self.entries[index].timing = "observed-poll".into();
                }
                self.finish(index, if failed { "error" } else { "complete" }, error, at);
                let seq = self.entries[index].seq;
                self.trim();
                Ok(json!({"accepted":true,"seq":seq,"updatedSeq":self.seq}))
            }
            "list" => {
                self.expire(now);
                let since = p["since"].as_u64().unwrap_or(0);
                let limit = p["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
                let filter = p["filter"].as_str().unwrap_or("").to_lowercase();
                let entries: Vec<_> = self
                    .entries
                    .iter()
                    .filter(|e| e.updated_seq > since && matches_filter(e, &filter))
                    .rev()
                    .take(limit)
                    .map(summary)
                    .collect();
                let mut value = self.status();
                value["entries"] = json!(entries);
                Ok(value)
            }
            "detail" => {
                let seq = p["seq"].as_u64().context("detail seq is required")?;
                let e = self
                    .entries
                    .iter()
                    .find(|e| e.seq == seq)
                    .context("observation was not retained")?;
                if let Some(max) = p.get("previewBytes") {
                    let max = max
                        .as_u64()
                        .filter(|n| *n <= 65536)
                        .context("previewBytes must be 0..65536")?
                        as usize;
                    let mut out = summary(e);
                    for (key, msg) in [("request", &e.request), ("response", &e.response)] {
                        out[key]["headers"] = json!(msg.headers);
                        out[key]["bodyScope"] = json!(msg.body_scope);
                        out[key]["body"] = json!(msg.body.as_deref().map(|s| preview(s, max)));
                        out[key]["bodyPreviewTruncated"] =
                            json!(msg.body.as_ref().is_some_and(|s| s.len() > max));
                    }
                    if let Some(tcp) = &e.tcp {
                        out["tcp"]["payloadHex"] = json!(tcp
                            .payload_hex
                            .as_deref()
                            .map(|s| preview(s, max - max % 2)));
                    }
                    return Ok(out);
                }
                Ok(serde_json::to_value(e)?)
            }
            "clear" => {
                self.entries.clear();
                self.total = 0;
                self.completed = 0;
                self.failed = 0;
                self.dropped = 0;
                self.http_total = 0;
                self.tcp_total = 0;
                self.tcp_errors = 0;
                self.tcp_sent_bytes = 0;
                self.tcp_received_bytes = 0;
                Ok(self.status())
            }
            _ => bail!("unknown network action: {action}"),
        }
    }
}
fn preview(value: &str, max: usize) -> &str {
    let mut end = value.len().min(max);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}
fn payload_bytes(e: &Entry) -> usize {
    e.request.body.as_ref().map_or(0, String::len)
        + e.response.body.as_ref().map_or(0, String::len)
        + e.tcp
            .as_ref()
            .and_then(|t| t.payload_hex.as_ref())
            .map_or(0, String::len)
}
fn summary(e: &Entry) -> Value {
    let mut value = json!({
        "seq":e.seq,"updatedSeq":e.updated_seq,"id":e.id,"kind":e.kind,"url":e.url,"method":e.method,
        "startedAtMs":e.started_at_ms,"endedAtMs":e.ended_at_ms,"durationMs":e.duration_ms,
        "transport":e.transport,"timing":e.timing,
        "status":e.status,"state":e.state,"error":e.error,
        "request":{"bodyBytes":e.request.body_bytes,"bodyBytesKnown":e.request.body_bytes_known,"bodyTruncated":e.request.body_truncated,"bodyCaptured":e.request.body_captured},
        "response":{"bodyBytes":e.response.body_bytes,"bodyBytesKnown":e.response.body_bytes_known,"bodyTruncated":e.response.body_truncated,"bodyCaptured":e.response.body_captured}
    });
    if let Some(tcp) = &e.tcp {
        // List refreshes must not clone payloads merely to remove them again.
        value["tcp"] = json!({
            "connectionId":tcp.connection_id,"event":tcp.event,"direction":tcp.direction,
            "source":tcp.source,"stage":tcp.stage,"localEndpoint":tcp.local_endpoint,
            "remoteEndpoint":tcp.remote_endpoint,"byteLength":tcp.byte_length,
            "payloadCaptured":tcp.payload_captured,"payloadTruncated":tcp.payload_truncated,
            "messageType":tcp.message_type
        });
    }
    value
}
fn matches_filter(e: &Entry, filter: &str) -> bool {
    if filter.is_empty()
        || [&e.url, &e.method, &e.state, &e.transport]
            .iter()
            .any(|s| s.to_lowercase().contains(filter))
    {
        return true;
    }
    e.tcp.as_ref().is_some_and(|tcp| {
        [
            tcp.connection_id.as_str(),
            tcp.event.as_str(),
            tcp.direction.as_str(),
            tcp.source.as_str(),
            tcp.stage.as_str(),
            tcp.local_endpoint.as_str(),
            tcp.remote_endpoint.as_str(),
            tcp.message_type.as_deref().unwrap_or(""),
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(filter))
    })
}
fn boolean_option(p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_bool()
            .with_context(|| format!("{key} must be boolean")),
    }
}
fn printable_string(p: &Value, key: &str, max: usize, optional: bool) -> Result<String> {
    if optional && p.get(key).map_or(true, Value::is_null) {
        return Ok(String::new());
    }
    let value = p[key]
        .as_str()
        .with_context(|| format!("{key} must be a string"))?;
    if value.len() > max || (!optional && value.is_empty()) || value.chars().any(char::is_control) {
        bail!("{key} is empty, non-printable or exceeds limit");
    }
    Ok(value.into())
}
fn tcp_observation(p: &Value, capture: bool, limit: usize) -> Result<TcpObservation> {
    let connection_id = printable_string(p, "connectionId", 128, false)?;
    let event = printable_string(p, "event", 16, false)?;
    if !matches!(event.as_str(), "data" | "connect" | "close" | "error") {
        bail!("invalid TCP event");
    }
    let direction = printable_string(p, "direction", 16, false)?;
    if !matches!(direction.as_str(), "send" | "receive" | "none")
        || (event == "data" && direction == "none")
    {
        bail!("invalid TCP direction");
    }
    let source = printable_string(p, "source", 128, false)?;
    let stage = printable_string(p, "stage", 16, false)?;
    if !matches!(stage.as_str(), "application" | "stream") {
        bail!("invalid TCP observation stage");
    }
    let local_endpoint = redact_url(&printable_string(p, "localEndpoint", 512, true)?);
    let remote_endpoint = redact_url(&printable_string(p, "remoteEndpoint", 512, true)?);
    let message_type = printable_string(p, "messageType", 128, true)?;
    let byte_length = p["byteLength"]
        .as_u64()
        .context("byteLength must be an unsigned integer")?;
    if event != "data" && byte_length != 0 {
        bail!("non-data TCP events cannot contain bytes");
    }
    let source_truncated = boolean_option(p, "payloadTruncated", false)?;
    let raw = match p.get("payloadHex") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str().context("payloadHex must be a hex string")?),
    };
    if let Some(raw) = raw {
        // Bound work independently from a possibly untrusted observed byte length.
        if raw.len() > 128 * 1024
            || raw.len() % 2 != 0
            || !raw.bytes().all(|b| b.is_ascii_hexdigit())
        {
            bail!("payloadHex is invalid or exceeds the 64 KiB input limit");
        }
        if raw.len() as u64 / 2 > byte_length {
            bail!("TCP payload prefix exceeds byteLength");
        }
    }
    let payload_hex = if capture && event == "data" {
        raw.map(|raw| raw[..raw.len().min(limit * 2)].to_ascii_lowercase())
    } else {
        None
    };
    let payload_captured = payload_hex.is_some();
    let payload_truncated = source_truncated
        || raw.is_some_and(|raw| raw.len() as u64 / 2 < byte_length)
        || payload_hex
            .as_ref()
            .is_some_and(|hex| hex.len() as u64 / 2 < byte_length);
    Ok(TcpObservation {
        connection_id,
        event,
        direction,
        source,
        stage,
        local_endpoint,
        remote_endpoint,
        byte_length,
        payload_hex,
        payload_captured,
        payload_truncated,
        message_type: (!message_type.is_empty()).then_some(message_type),
    })
}
fn integer_option(p: &Value, key: &str, default: usize, min: usize, max: usize) -> Result<usize> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => {
            let n = v.as_u64().context(format!("{key} must be an integer"))? as usize;
            if n < min || n > max {
                bail!("{key} must be {min}..{max}");
            }
            Ok(n)
        }
    }
}
fn bounded_string(p: &Value, key: &str, max: usize) -> Result<String> {
    let s = p[key].as_str().context(format!("{key} is required"))?;
    if s.is_empty() || s.len() > max {
        bail!("{key} is empty or exceeds limit");
    }
    Ok(s.into())
}
fn sensitive(name: &str) -> bool {
    let n: String = decode_form(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    [
        "token",
        "secret",
        "password",
        "passwd",
        "authorization",
        "signature",
        "cookie",
        "credential",
        "privatekey",
        "apikey",
        "accesskey",
        "sessionid",
        "sessionkey",
        "phone",
        "email",
    ]
    .iter()
    .any(|part| n.contains(part))
        || n.ends_with("sign")
        || n.ends_with("auth")
        || matches!(
            n.as_str(),
            "signature" | "pwd" | "cred" | "authcode" | "smscode" | "verificationcode" | "captcha"
        )
}
fn decode_form(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(high), Some(low)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn redact_pairs(s: &str) -> String {
    s.split('&')
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            if sensitive(key) {
                format!("{key}=%3CREDACTED%3E")
            } else if part.contains('=') {
                format!("{key}={value}")
            } else {
                key.into()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}
fn redact_url(url: &str) -> String {
    let base = url.split('#').next().unwrap_or("");
    let (path, query) = base
        .split_once('?')
        .map_or((base, None), |(p, q)| (p, Some(q)));
    let path = if let Some((scheme, rest)) = path.split_once("://") {
        let end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((_, host)) = authority.rsplit_once('@') {
            format!("{scheme}://%3CREDACTED%3E@{host}{}", &rest[end..])
        } else {
            path.into()
        }
    } else {
        path.into()
    };
    query.map_or_else(|| path.clone(), |q| format!("{path}?{}", redact_pairs(q)))
}
fn redact_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                if sensitive(key) {
                    *v = REDACTED.into();
                } else {
                    redact_json(v);
                }
            }
        }
        Value::Array(list) => {
            for v in list {
                redact_json(v);
            }
        }
        _ => (),
    }
}
fn message(p: &Value, capture: bool, limit: usize) -> Message {
    let mut headers = BTreeMap::new();
    let mut bytes = 0;
    if let Some(map) = p["headers"].as_object() {
        for (key, value) in map.iter().take(128) {
            if key.len() > 256 {
                continue;
            }
            let raw = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if raw.len() > 8192 {
                continue;
            }
            let value = if sensitive(key) {
                REDACTED.into()
            } else if matches!(
                key.to_ascii_lowercase().as_str(),
                "location" | "content-location" | "referer" | "referrer" | "origin"
            ) {
                redact_url(&raw)
            } else {
                raw
            };
            bytes += key.len() + value.len();
            if bytes > MAX_HEADER_BYTES {
                break;
            }
            headers.insert(key.clone(), value);
        }
    }
    let raw = p["body"].as_str();
    let body_bytes = p["bodyBytes"]
        .as_u64()
        .unwrap_or_else(|| raw.map_or(0, |s| s.len() as u64))
        .max(raw.map_or(0, |s| s.len() as u64));
    let truncated = p["bodyTruncated"] == true
        || body_bytes > limit as u64
        || raw.is_some_and(|s| body_bytes > s.len() as u64);
    let mut result = Message {
        body_scope: (p["bodyScope"] == "qt-unread-buffer").then_some("qt-unread-buffer"),
        headers,
        body: None,
        body_bytes,
        body_bytes_known: p["bodyBytesKnown"] != false,
        body_truncated: truncated,
        body_captured: false,
    };
    if !capture || truncated {
        return result;
    }
    let Some(raw) = raw else {
        return result;
    };
    let safe = if raw.is_empty() {
        Some(String::new())
    } else if let Ok(mut json) = dtnext_json::from_str::<Value>(raw) {
        redact_json(&mut json);
        Some(json.to_string())
    } else if raw.contains('=') && !raw.contains(['\r', '\n', '{', '}']) {
        Some(redact_pairs(raw))
    } else {
        None
    };
    if let Some(safe) = safe {
        if safe.len() <= limit {
            result.body = Some(safe);
            result.body_captured = true;
        } else {
            result.body_truncated = true;
        }
    }
    result
}
fn directory() -> PathBuf {
    std::env::var_os("DTNEXT_NETWORK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(target_os = "android")]
            {
                crate::android::data_dir().join("dtnext-captures")
            }
            #[cfg(not(target_os = "android"))]
            {
                std::env::current_exe()
                    .unwrap_or_default()
                    .with_file_name("dtnext-captures")
            }
        })
}
fn utc_iso(ms: u64) -> String {
    // Gregorian civil date from Unix days, without introducing a date dependency.
    let ms = ms.min(253_402_300_799_999);
    let seconds = ms / 1000;
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1000
    )
}
fn har_headers(headers: &BTreeMap<String, String>) -> Vec<Value> {
    headers
        .iter()
        .map(|(name, value)| json!({"name":name,"value":value}))
        .collect()
}
fn har_query(url: &str) -> Vec<Value> {
    url.split_once('?')
        .map(|(_, query)| {
            query
                .split('&')
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let (name, value) = part.split_once('=').unwrap_or((part, ""));
                    json!({"name":decode_form(name),"value":decode_form(value)})
                })
                .collect()
        })
        .unwrap_or_default()
}
fn mime(message: &Message) -> String {
    message
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| "application/json".into())
}
fn har_entry(e: &Entry) -> Value {
    let mut request = json!({
        "method":e.method,"url":e.url,"httpVersion":"","cookies":[],
        "headers":har_headers(&e.request.headers),"queryString":har_query(&e.url),"headersSize":-1,"bodySize":if e.request.body_bytes_known {json!(e.request.body_bytes)} else {json!(-1)}
    });
    if let Some(body) = &e.request.body {
        request["postData"] = json!({"mimeType":mime(&e.request),"text":body});
    }
    let mut content = json!({"size":if e.response.body_bytes_known {json!(e.response.body_bytes)} else {json!(-1)},"mimeType":mime(&e.response)});
    if let Some(body) = &e.response.body {
        content["text"] = body.clone().into();
    }
    json!({
        "startedDateTime":utc_iso(e.started_at_ms),"time":e.duration_ms.unwrap_or(0),
        "request":request,
        "response":{"status":e.status.unwrap_or(0),"statusText":"","httpVersion":"","cookies":[],
            "headers":har_headers(&e.response.headers),"content":content,"redirectURL":"","headersSize":-1,"bodySize":if e.response.body_bytes_known {json!(e.response.body_bytes)} else {json!(-1)}},
        "cache":{},"timings":{"send":0,"wait":e.duration_ms.unwrap_or(0),"receive":0},
        "_dtnext":{"seq":e.seq,"state":e.state,"error":e.error,"transport":e.transport,"timing":e.timing,
            "responseBodyScope":e.response.body_scope,
            "requestBodyTruncated":e.request.body_truncated,"responseBodyTruncated":e.response.body_truncated}
    })
}
fn export_document(entries: &[Entry], format: &str) -> Value {
    if format == "har" {
        json!({"log":{"version":"1.2","creator":{"name":"DTNext network capture","version":"1"},
            "entries":entries.iter().filter(|e|e.kind=="http").map(har_entry).collect::<Vec<_>>(),
            "_dtnext":{"omittedTcpEntries":entries.iter().filter(|e|e.kind=="tcp").count(),
                "coverage":"HTTP entries only; TCP observations are available in JSON export"}}})
    } else {
        json!({"schemaVersion":2,"source":"dtnext-network","redacted":!entries.iter().any(|e|e.tcp.as_ref().is_some_and(|t|t.payload_captured)),
            "httpRedacted":true,"tcpPayloadsRedacted":false,
            "coverage":"Application/stream observations, not link-layer packets or reconstructed TCP segments",
            "entries":entries})
    }
}
fn local_export_path(raw: &str) -> Result<PathBuf> {
    use std::path::Component;
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        bail!("export path must be a nonempty local absolute path");
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        bail!("export path must be absolute and cannot contain '..'");
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        {
            bail!("export path must be on a local drive");
        }
        for component in path.components() {
            if let Component::Normal(name) = component {
                let name = name.to_string_lossy();
                let stem = name
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_ascii_uppercase();
                let reserved = matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                ) || (["COM", "LPT"].iter().any(|prefix| stem.starts_with(prefix))
                    && stem.get(3..).is_some_and(|suffix| {
                        matches!(
                            suffix,
                            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                        )
                    }));
                if reserved
                    || name.ends_with([' ', '.'])
                    || name.contains([':', '<', '>', '"', '|', '?', '*'])
                {
                    bail!("export path contains an invalid Windows filename");
                }
            }
        }
    }
    Ok(path)
}

fn configured_export_path(payload: &Value, format: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let parse = |key| match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            local_export_path(value.as_str().context("export path must be text")?).map(Some)
        }
    };
    let directory_path = parse("directory")?;
    let file = parse("path")?;
    if let Some(file) = file {
        if directory_path.is_some() {
            bail!("choose an export directory or file, not both");
        }
        if !file
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
        {
            bail!("export file extension must match the selected format");
        }
        let parent = file
            .parent()
            .context("export file requires a parent directory")?
            .to_path_buf();
        return Ok((parent, Some(file)));
    }
    Ok((directory_path.unwrap_or_else(directory), None))
}

fn write_export(
    target: &std::path::Path,
    directory: &std::path::Path,
    entries: &[Entry],
    format: &str,
) -> Result<()> {
    std::fs::create_dir_all(directory)?;
    // If open fails (notably AlreadyExists), never delete the existing file.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let result = (|| -> Result<()> {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, &export_document(entries, format))?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(target);
    }
    result
}

fn export_to(shared: &Arc<Mutex<Store>>, format: &str, payload: &Value) -> Result<Value> {
    if !matches!(format, "har" | "json") {
        bail!("export format must be har or json");
    }
    let (directory, target) = configured_export_path(payload, format)?;
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.export.busy {
        bail!("network export is already running");
    }
    s.expire(super::recording::now_ms());
    let snapshot: Vec<_> = s.entries.iter().cloned().collect();
    let target = target.unwrap_or_else(|| {
        directory.join(format!(
            "network-{}-{}-{}.{}",
            std::process::id(),
            super::recording::now_ms(),
            s.seq,
            format
        ))
    });
    s.export = Export {
        busy: true,
        path: None,
        error: None,
    };
    let state = shared.clone();
    let format = format.to_owned();
    let spawned = std::thread::Builder::new()
        .name("dtnext-network-export".into())
        .spawn(move || {
            let result = write_export(&target, &directory, &snapshot, &format);
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.export.busy = false;
            match result {
                Ok(()) => s.export.path = Some(target.display().to_string()),
                Err(e) => s.export.error = Some(format!("network export failed: {e:#}")),
            }
        });
    if let Err(e) = spawned {
        s.export.busy = false;
        s.export.error = Some(e.to_string());
        return Err(e.into());
    }
    Ok(s.status())
}
/// Host API used by the Lua plugin, named pipe and command-line client.
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    if action.starts_with("safe-") {
        return super::safe_observation::dispatch(action, &payload);
    }
    if super::safe_observation::policy() && matches!(action, "request" | "response" | "tcp") {
        return super::safe_observation::observe(action, &payload);
    }
    let shared = STORE.get_or_init(|| Arc::new(Mutex::new(Store::default())));
    if action == "export" {
        return export_to(
            shared,
            payload["format"].as_str().unwrap_or("har"),
            &payload,
        );
    }
    if action == "validate-export-directory" {
        let path = local_export_path(
            payload["directory"]
                .as_str()
                .context("directory is required")?,
        )?;
        return Ok(json!({"directory":path.display().to_string()}));
    }
    shared.lock().unwrap_or_else(|p| p.into_inner()).action(
        action,
        &payload,
        super::recording::now_ms(),
    )
}

pub fn stop_transport(transport: &str) {
    let Some(shared) = STORE.get() else {
        return;
    };
    let mut store = shared.lock().unwrap_or_else(|p| p.into_inner());
    let at = crate::plugin::recording::now_ms();
    for index in 0..store.entries.len() {
        if store.entries[index].transport == transport && store.entries[index].state == "pending" {
            store.finish(index, "stopped", Some("capture stopped".into()), at);
        }
    }
}
