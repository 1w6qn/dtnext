//! Explicit, expiring read-only observation sessions for the existing client adapters.
//! No raw payload or identifying metadata enters the ring.
use anyhow::{bail, Result};
use dtnext_ops::official_observation::{self as safe, *};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Mutex, OnceLock,
};
const LEASE_MS: u64 = 15_000;
const MAX: usize = 500;
static POLICY: AtomicBool = AtomicBool::new(false);
static UNTIL: AtomicU64 = AtomicU64::new(0);
static CORE: OnceLock<Mutex<Ring>> = OnceLock::new();
fn now() -> u64 {
    super::recording::now_ms()
}
pub fn policy() -> bool {
    POLICY.load(Ordering::Acquire)
}
pub fn active() -> bool {
    policy() && now() < UNTIL.load(Ordering::Acquire)
}
#[derive(Default)]
struct Ring {
    ready: bool,
    session: u64,
    seq: u64,
    dropped: u64,
    rows: VecDeque<SafeRecord>,
    pending: HashMap<String, (u64, Route)>,
    adapters: Vec<String>,
}
fn core() -> &'static Mutex<Ring> {
    CORE.get_or_init(Default::default)
}
impl Ring {
    fn page(&self, since: u64, limit: usize) -> SafePage {
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter(|r| r.updated_seq > since)
            .cloned()
            .collect();
        rows.sort_by_key(|r| r.updated_seq);
        rows.truncate(limit);
        SafePage {
            capability: CAPABILITY,
            session: self.session,
            active: active(),
            supported: cfg!(windows),
            producer_ready: self.ready && policy() && cfg!(windows),
            last_seq: self.seq,
            dropped: self.dropped,
            rows,
            adapters: self.adapters.clone(),
        }
    }
    fn next(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }
    fn push(&mut self, row: SafeRecord) {
        if self.rows.len() >= MAX {
            if let Some(old) = self.rows.pop_front() {
                self.pending.retain(|_, (seq, _)| *seq != old.seq);
                self.dropped += 1
            }
        }
        self.rows.push_back(row);
    }
    fn stop_pending(&mut self, kind: State) {
        self.pending.clear();
        for i in 0..self.rows.len() {
            if self.rows[i].state == State::Pending {
                let next = self.next();
                let r = &mut self.rows[i];
                r.updated_seq = next;
                r.state = kind;
                r.duration_ms = Some(now().saturating_sub(r.at_ms).min(86_400_000))
            }
        }
    }
    fn expire(&mut self) {
        if self.session != 0 && !active() && !self.pending.is_empty() {
            self.stop_pending(State::Stopped)
        }
        let at = now();
        let expired: Vec<_> = self
            .rows
            .iter()
            .filter(|r| r.state == State::Pending && at.saturating_sub(r.at_ms) >= 60_000)
            .map(|r| r.seq)
            .collect();
        for seq in expired {
            self.pending.retain(|_, (n, _)| *n != seq);
            let next = self.next();
            if let Some(r) = self.rows.iter_mut().find(|r| r.seq == seq) {
                r.state = State::Timeout;
                r.updated_seq = next;
                r.duration_ms = Some(60_000)
            }
        }
    }
}
fn render(page: SafePage) -> Result<Value> {
    Ok(serde_json::to_value(page)?)
}
fn lease_ok(r: &Ring, p: &Value) -> bool {
    r.session != 0 && p["session"].as_u64() == Some(r.session)
}
pub fn dispatch(action: &str, p: &Value) -> Result<Value> {
    let mut r = core().lock().unwrap_or_else(|e| e.into_inner());
    r.expire();
    let limit = p["limit"].as_u64().unwrap_or(100).clamp(1, 200) as usize;
    let since = p["since"].as_u64().unwrap_or(0);
    match action {
        "safe-policy" => {
            let enabled = p["enabled"] == true;
            if !enabled || p["ready"] != true {
                UNTIL.store(0, Ordering::Release);
                r.stop_pending(State::Stopped);
            }
            POLICY.store(enabled, Ordering::Release);
            r.ready = enabled && p["ready"] == true;
            r.adapters = p["adapters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|a| safe::supported_adapter(a))
                .map(str::to_owned)
                .collect();
            if r.adapters.is_empty() {
                r.ready = false;
                UNTIL.store(0, Ordering::Release);
                r.stop_pending(State::Stopped);
            }
            render(r.page(0, 0))
        }
        "safe-status" => render(r.page(0, 0)),
        "safe-active" => Ok(json!({"active":active()})),
        "safe-start" => {
            if !cfg!(windows) || !policy() || !r.ready {
                bail!("safe observation producer is not ready")
            }
            if active() {
                bail!("safe observation already has an active lease")
            }
            r.session = r.session.saturating_add(1);
            r.rows.clear();
            r.pending.clear();
            r.dropped = 0;
            r.seq = 0;
            UNTIL.store(now().saturating_add(LEASE_MS), Ordering::Release);
            render(r.page(0, 0))
        }
        "safe-list" => {
            if !lease_ok(&r, p) || !active() {
                bail!("safe observation lease unavailable or expired")
            }
            UNTIL.store(now().saturating_add(LEASE_MS), Ordering::Release);
            render(r.page(since, limit))
        }
        "safe-stop" => {
            if !lease_ok(&r, p) {
                bail!("safe observation lease mismatch")
            }
            UNTIL.store(0, Ordering::Release);
            r.stop_pending(State::Stopped);
            render(r.page(since, MAX))
        }
        "safe-allow" => {
            if !active() {
                return Ok(json!({"allowed":false}));
            }
            let allow = p["url"]
                .as_str()
                .zip(p["method"].as_str().and_then(Method::parse))
                .and_then(|(url, method)| safe::classify(url, method).map(|route| (url, route)));
            Ok(match allow {
                Some((url, route)) => {
                    json!({"allowed":true,"url":url.split('?').next(),"bodyAllowed":route.body_allowed()})
                }
                None => json!({"allowed":false}),
            })
        }
        _ => bail!("unknown safe observation operation"),
    }
}
pub fn observe(action: &str, p: &Value) -> Result<Value> {
    if !active() {
        return Ok(json!({"accepted":false}));
    }
    let mut r = core().lock().unwrap_or_else(|e| e.into_inner());
    if !active() {
        return Ok(json!({"accepted":false}));
    }
    r.expire();
    let at = p["atMs"].as_u64().unwrap_or_else(now);
    let payload = |route, request| {
        project_payload(
            route,
            request,
            p["body"].as_str(),
            p["bodyBytes"]
                .as_u64()
                .filter(|_| p["bodyBytesKnown"] != false),
            p["bodyTruncated"] == true,
        )
    };
    let id = || {
        p["id"].as_str().filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    };
    match action {
        "request" => {
            let Some(id) = id() else {
                return Ok(json!({"accepted":false}));
            };
            let Some(method) = p["method"].as_str().and_then(Method::parse) else {
                return Ok(json!({"accepted":false}));
            };
            let Some(route) = p["url"].as_str().and_then(|url| classify(url, method)) else {
                return Ok(json!({"accepted":false}));
            };
            if r.pending.contains_key(id) {
                return Ok(json!({"accepted":false}));
            }
            let seq = r.next();
            let record = SafeRecord {
                seq,
                updated_seq: seq,
                at_ms: at,
                source: Source::LiveOfficial,
                protocol: route.protocol(),
                state: State::Pending,
                duration_ms: None,
                status: None,
                method: Some(method),
                route: Some(route),
                tcp: None,
                request: payload(route, true),
                response: Payload::default(),
            };
            if let Some(record) = record.checked() {
                r.pending.insert(id.to_owned(), (seq, route));
                r.push(record);
                return Ok(json!({"accepted":true,"seq":seq}));
            }
        }
        "response" => {
            let Some(id) = id() else {
                return Ok(json!({"accepted":false}));
            };
            let Some((seq, route)) = r.pending.remove(id) else {
                return Ok(json!({"accepted":false}));
            };
            let next = r.next();
            if let Some(record) = r.rows.iter_mut().find(|v| v.seq == seq) {
                record.updated_seq = next;
                record.response = payload(route, false);
                record.status = p["status"]
                    .as_u64()
                    .and_then(|s| u16::try_from(s).ok())
                    .filter(|s| (100..=599).contains(s));
                record.duration_ms = Some(at.saturating_sub(record.at_ms).min(86_400_000));
                record.state = if p["error"].is_string() || record.status.is_none_or(|s| s >= 400) {
                    State::Error
                } else {
                    State::Complete
                };
                return Ok(json!({"accepted":true,"updatedSeq":next}));
            }
        }
        "tcp" => {
            let serializer = match p["source"].as_str() {
                Some("ServerNetMsgSerializer") => Serializer::Server,
                Some("LongServiceNetMsgSerializer") => Serializer::LongService,
                _ => return Ok(json!({"accepted":false})),
            };
            let direction = match p["direction"].as_str() {
                Some("send") => Direction::Send,
                Some("receive") => Direction::Receive,
                _ => return Ok(json!({"accepted":false})),
            };
            if p["stage"] != "application" || p["event"] != "data" {
                return Ok(json!({"accepted":false}));
            }
            let main = p["messageType"]
                .as_str()
                .and_then(|v| v.split_once(':'))
                .and_then(|(m, _)| m.parse().ok());
            if let (Some(main), Some(bytes)) = (main, p["byteLength"].as_u64()) {
                let seq = r.next();
                let record = SafeRecord {
                    seq,
                    updated_seq: seq,
                    at_ms: at,
                    source: Source::LiveOfficial,
                    protocol: Protocol::Tcp,
                    state: State::Observed,
                    duration_ms: None,
                    status: None,
                    method: None,
                    route: None,
                    tcp: Some(TcpMeta {
                        serializer,
                        context: None,
                        direction,
                        main,
                        sub: None,
                        bytes,
                        decoded: false,
                    }),
                    request: Payload::metadata(None),
                    response: Payload::metadata(None),
                };
                if let Some(record) = record.checked() {
                    r.push(record);
                    return Ok(json!({"accepted":true,"seq":seq}));
                }
            }
        }
        _ => {}
    }
    Ok(json!({"accepted":false}))
}
