use super::filters::{
    boolean_option, bounded_string, integer_option, matches_filter, payload_bytes, preview,
    summary, tcp_observation,
};
use super::redaction::{message, redact_url};
use super::*;

impl Store {
    pub(super) fn status(&self) -> Value {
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
    pub(super) fn finish(&mut self, index: usize, state: &str, error: Option<String>, at: u64) {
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
    pub(super) fn expire(&mut self, now: u64) {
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
    pub(super) fn action(&mut self, action: &str, p: &Value, now: u64) -> Result<Value> {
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
