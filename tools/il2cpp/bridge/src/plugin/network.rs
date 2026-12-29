//! Bounded process-local HTTP and TCP observations. Filesystem work happens only
//! on export. HTTP credentials are redacted; binary TCP payloads require opt-in.

mod export;
mod filters;
mod record;
mod redaction;

use export::{export_to, local_export_path};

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
