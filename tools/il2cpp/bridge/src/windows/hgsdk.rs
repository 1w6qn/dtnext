//! Observe HGSDK's in-process Qt HTTP path without changing requests or TLS.
#![cfg(windows)]
#[path = "hgsdk/qt.rs"]
mod qt;
use super::{trace_hook_is_installed, trace_hook_matches, unhook_trace_hook, TraceHook};
use crate::plugin::safe_observation as safe;
use anyhow::{bail, Context, Result};
use dtnext_ops::official_observation::{self as projection, classify, Method};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
const CREATE: &str = "?createRequest@QNetworkAccessManager@@MEAAPEAVQNetworkReply@@W4Operation@1@AEBVQNetworkRequest@@PEAVQIODevice@@@Z";
const FINISHED: &str = "?finished@QNetworkReply@@QEAAXXZ";
const MAX_PENDING: usize = 256;
const MAX_QUEUE: usize = 512;
const MAX_BYTES: usize = 2 * crate::plugin::network::FULL_HTTP_LIMIT + 64 * 1024;
static ENABLED: AtomicBool = AtomicBool::new(false);
static BODIES: AtomicBool = AtomicBool::new(false);
static LIMIT: AtomicUsize = AtomicUsize::new(16 * 1024);
static GENERATION: AtomicU64 = AtomicU64::new(1);
static SEQUENCE: AtomicU64 = AtomicU64::new(1);
static OBSERVED: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static INVALID: AtomicU64 = AtomicU64::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static API: OnceLock<qt::Api> = OnceLock::new();
static CONTROL: Mutex<Control> = Mutex::new(Control {
    hooks: Vec::new(),
    error: None,
    waiting_for_modules: false,
});
static CORE: Mutex<Core> = Mutex::new(Core {
    pending: None,
    events: VecDeque::new(),
    bytes: 0,
});
struct Control {
    hooks: Vec<(u64, TraceHook)>,
    error: Option<String>,
    waiting_for_modules: bool,
}
struct Core {
    pending: Option<HashMap<usize, Pending>>,
    events: VecDeque<Event>,
    bytes: usize,
}
struct Pending {
    id: String,
    at: u64,
    public_version: bool,
}
struct Event {
    generation: u64,
    kind: &'static str,
    id: String,
    at: u64,
    url: String,
    method: String,
    headers: BTreeMap<String, String>,
    body: Option<Vec<u8>>,
    size: Option<usize>,
    truncated: bool,
    status: Option<i32>,
    error: Option<&'static str>,
}
impl Event {
    fn bytes(&self) -> usize {
        self.id.len()
            + self.url.len()
            + self.method.len()
            + self
                .headers
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>()
            + self.body.as_ref().map_or(0, Vec::len)
    }
}
fn now() -> u64 {
    crate::plugin::recording::now_ms()
}
fn api() -> Result<&'static qt::Api> {
    if let Some(api) = API.get() {
        return Ok(api);
    }
    let value = qt::Api::load()?;
    let _ = API.set(value);
    Ok(API.get().unwrap())
}
fn push(core: &mut Core, event: Event) -> bool {
    let bytes = event.bytes();
    if core.events.len() >= MAX_QUEUE || core.bytes + bytes > MAX_BYTES {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    core.bytes += bytes;
    core.events.push_back(event);
    true
}
unsafe fn request(
    operation: usize,
    request: usize,
    device: usize,
    generation: u64,
) -> Result<Option<Event>> {
    let api = api()?;
    let url = api.url(request as qt::Ptr, false)?;
    if !url.starts_with("https://") && !url.starts_with("http://") {
        bail!("not an HTTP SDK request");
    }
    let method = match operation {
        1 => "HEAD",
        2 => "GET",
        3 => "PUT",
        4 => "POST",
        5 => "DELETE",
        _ => "CUSTOM",
    }
    .to_owned();
    let safe_mode = safe::policy();
    let url = if safe_mode {
        if !safe::active()
            || Method::parse(&method)
                .and_then(|m| classify(&url, m))
                .is_none()
        {
            return Ok(None);
        }
        url.split('?').next().unwrap_or_default().to_owned()
    } else {
        url
    };
    let headers = if safe_mode {
        BTreeMap::new()
    } else {
        api.headers(request as qt::Ptr, false)?
    };
    let (size, body, truncated) = if !safe_mode && BODIES.load(Ordering::Relaxed) {
        match api.request_body(device as qt::Ptr, LIMIT.load(Ordering::Relaxed))? {
            Some((size, body)) => {
                let truncated = body.is_none();
                (Some(size), body, truncated)
            }
            None => (None, None, true),
        }
    } else {
        (None, None, false)
    };
    Ok(Some(Event {
        generation,
        kind: "request",
        id: format!(
            "hgsdk-{}-{}",
            generation,
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
        at: now(),
        method,
        url,
        headers,
        body,
        size,
        truncated,
        status: None,
        error: None,
    }))
}
unsafe extern "C" fn create_callback(
    manager: usize,
    operation: usize,
    req: usize,
    device: usize,
) -> usize {
    let generation = GENERATION.load(Ordering::SeqCst);
    let event = if ENABLED.load(Ordering::Acquire) && (!safe::policy() || safe::active()) {
        match std::panic::catch_unwind(|| request(operation, req, device, generation)) {
            Ok(Ok(value)) => value,
            _ => {
                INVALID.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    } else {
        None
    };
    let address = ORIGINAL.load(Ordering::Acquire);
    if address == 0 {
        return 0;
    }
    let original: unsafe extern "C" fn(usize, usize, usize, usize) -> usize =
        std::mem::transmute(address);
    let reply = original(manager, operation, req, device);
    if let Some(event) = event {
        if reply != 0
            && ENABLED.load(Ordering::Acquire)
            && generation == GENERATION.load(Ordering::SeqCst)
        {
            if let Ok(mut core) = CORE.try_lock() {
                if core.pending.as_ref().map_or(0, HashMap::len) < MAX_PENDING {
                    let pending = Pending {
                        id: event.id.clone(),
                        at: event.at,
                        public_version: safe::policy()
                            && Method::parse(&event.method)
                                .and_then(|method| classify(&event.url, method))
                                == Some(projection::Route::Version),
                    };
                    if push(&mut core, event) {
                        core.pending
                            .get_or_insert_with(HashMap::new)
                            .insert(reply, pending);
                        OBSERVED.fetch_add(1, Ordering::Relaxed);
                    }
                } else {
                    DROPPED.fetch_add(1, Ordering::Relaxed);
                }
            } else {
                DROPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    reply
}
unsafe extern "C" fn finished_callback(reply: usize, _: usize, _: usize, _: usize) {
    if !ENABLED.load(Ordering::Acquire) || (safe::policy() && !safe::active()) {
        return;
    }
    let generation = GENERATION.load(Ordering::SeqCst);
    let pending = match CORE.try_lock() {
        Ok(mut core) => core.pending.as_mut().and_then(|map| map.remove(&reply)),
        Err(_) => {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            None
        }
    };
    let Some(pending) = pending else {
        return;
    };
    let result = std::panic::catch_unwind(|| -> Result<Event> {
        let api = api()?;
        let (status, error) = api.status(reply as qt::Ptr);
        let safe_mode = safe::policy();
        let headers = if safe_mode {
            BTreeMap::new()
        } else {
            api.headers(reply as qt::Ptr, true)?
        };
        let (size, body, truncated) = if !safe_mode && BODIES.load(Ordering::Relaxed) {
            let (n, body) = api.response_body(reply as qt::Ptr, LIMIT.load(Ordering::Relaxed))?;
            let truncated = body.is_none();
            (Some(n), body, truncated)
        } else if safe_mode && pending.public_version {
            // Only the public version document may contribute version fields.
            // The Qt unread-buffer bytes are discarded before entering the queue.
            let (n, body) = api.response_body(reply as qt::Ptr, projection::MAX_BODY_BYTES)?;
            let truncated = body.is_none();
            let projected = projection::project_payload(
                projection::Route::Version,
                false,
                body.as_deref().and_then(|v| std::str::from_utf8(v).ok()),
                Some(n as u64),
                truncated,
            );
            let mut public = serde_json::Map::new();
            for field in projected.fields {
                match field {
                    projection::Field::ClientVersion(v) => {
                        public.insert("clientVersion".into(), v.into());
                    }
                    projection::Field::ResourceVersion(v) => {
                        public.insert("resVersion".into(), v.into());
                    }
                    _ => {}
                }
            }
            (
                Some(n),
                (!public.is_empty())
                    .then(|| serde_json::to_vec(&public))
                    .transpose()?,
                truncated,
            )
        } else {
            (None, None, false)
        };
        Ok(Event {
            generation,
            kind: "response",
            id: pending.id,
            at: now(),
            url: String::new(),
            method: String::new(),
            headers,
            body,
            size,
            truncated,
            status,
            error: (error != 0).then_some("transport_error"),
        })
    });
    match result {
        Ok(Ok(event)) => {
            if ENABLED.load(Ordering::Acquire) && generation == GENERATION.load(Ordering::SeqCst) {
                if let Ok(mut core) = CORE.try_lock() {
                    push(&mut core, event);
                } else {
                    DROPPED.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        _ => {
            INVALID.fetch_add(1, Ordering::Relaxed);
        }
    }
}
fn create_trace() -> TraceHook {
    unsafe {
        std::mem::transmute(
            create_callback as unsafe extern "C" fn(usize, usize, usize, usize) -> usize,
        )
    }
}
pub fn status() -> Value {
    let control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let core = CORE.lock().unwrap_or_else(|p| p.into_inner());
    let installed = control.hooks.len() == 2
        && control
            .hooks
            .iter()
            .all(|(code, callback)| trace_hook_matches(*code, *callback));
    json!({"enabled":ENABLED.load(Ordering::Acquire),"installed":installed,"waitingForModules":ENABLED.load(Ordering::Acquire)&&control.waiting_for_modules,"adapter":"HGSDK/QtNetwork","transport":"hgsdk-qt","qtVersion":API.get().map(|api|api.version.as_str()),"captureBodies":BODIES.load(Ordering::Relaxed),"bodyLimitKb":LIMIT.load(Ordering::Relaxed)/1024,"observed":OBSERVED.load(Ordering::Relaxed),"dropped":DROPPED.load(Ordering::Relaxed),"invalid":INVALID.load(Ordering::Relaxed),"pending":core.pending.as_ref().map_or(0,HashMap::len),"queued":core.events.len(),"error":control.error,"coverage":"In-process Qt HTTP used by HGSDK, including other users of the same Qt modules; external WebEngine and launcher processes are not captured. Streaming request bodies may be unavailable."})
}
pub fn start(payload: Value) -> Result<Value> {
    let fields = payload
        .as_object()
        .context("HGSDK capture options must be an object")?;
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "captureBodies" | "bodyLimitKb"))
    {
        bail!("unknown HGSDK capture option");
    }
    let bodies = match payload.get("captureBodies") {
        Some(v) => v.as_bool().context("captureBodies must be boolean")?,
        None => false,
    };
    let limit = match payload.get("bodyLimitKb") {
        Some(v) => v
            .as_u64()
            .filter(|n| {
                (1..=64).contains(n)
                    || *n == (crate::plugin::network::FULL_HTTP_LIMIT / 1024) as u64
            })
            .context("bodyLimitKb must be 1..64 or 4096")?,
        None => 16,
    };
    BODIES.store(bodies, Ordering::Relaxed);
    LIMIT.store(limit as usize * 1024, Ordering::Relaxed);
    ENABLED.store(true, Ordering::Release);
    let mut control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let result = (|| -> Result<()> {
        let api = api()?;
        let code = qt::Api::symbol(api.network, CREATE)? as u64;
        let finished = qt::Api::symbol(api.network, FINISHED)? as u64;
        for (address, callback) in [
            (code, create_trace()),
            (finished, finished_callback as TraceHook),
        ] {
            if trace_hook_is_installed(address) && !trace_hook_matches(address, callback) {
                bail!("HGSDK Qt entry is already owned by another hook");
            }
        }
        if !trace_hook_matches(finished, finished_callback) {
            super::install_trace_hook_at(
                finished as usize,
                "QNetworkReply.finished",
                finished_callback,
                true,
                "hgsdk-finished",
            )?;
        }
        if !trace_hook_matches(finished, finished_callback) {
            bail!("HGSDK finished entry ownership changed during installation");
        }
        if !control.hooks.iter().any(|(c, _)| *c == finished) {
            control.hooks.push((finished, finished_callback));
        }
        super::install_around4_hook(code as usize, create_callback, &ORIGINAL, "hgsdk-create")?;
        if !control.hooks.iter().any(|(c, _)| *c == code) {
            control.hooks.push((code, create_trace()));
        }
        Ok(())
    })();
    control.waiting_for_modules = result
        .as_ref()
        .err()
        .is_some_and(|error| error.downcast_ref::<qt::ModulesNotLoaded>().is_some());
    control.error = result.err().map(|error| format!("{error:#}"));
    if control.error.is_some() {
        // Roll back owned entries after a partial installation, retaining any
        // failed restoration for stop/retry. Never remove a foreign entry.
        let mut cleanup_error = None;
        control.hooks.retain(|(code, callback)| {
            if !trace_hook_matches(*code, *callback) {
                return false;
            }
            match unhook_trace_hook(*code) {
                Ok(_) => false,
                Err(error) => {
                    cleanup_error = Some(error);
                    true
                }
            }
        });
        if let Some(error) = cleanup_error {
            control.error = Some(format!(
                "{}; cleanup: {error:#}",
                control.error.as_deref().unwrap_or_default()
            ));
        }
    }
    drop(control);
    Ok(status())
}
pub fn stop() -> Result<Value> {
    ENABLED.store(false, Ordering::Release);
    clear_pending();
    let mut control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let mut failure = None;
    control.hooks.retain(|(code, callback)| {
        if !trace_hook_matches(*code, *callback) {
            return false;
        }
        match unhook_trace_hook(*code) {
            Ok(_) => false,
            Err(error) => {
                failure = Some(error);
                true
            }
        }
    });
    control.error = failure.as_ref().map(|e| format!("{e:#}"));
    control.waiting_for_modules = false;
    drop(control);
    crate::plugin::network::stop_transport("hgsdk-qt");
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(status())
}
pub fn clear_pending() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let mut core = CORE.lock().unwrap_or_else(|p| p.into_inner());
    core.events.clear();
    core.bytes = 0;
    if let Some(pending) = &mut core.pending {
        pending.clear();
    }
}
pub fn drain() {
    let (events, generation) = {
        let mut core = CORE.lock().unwrap_or_else(|p| p.into_inner());
        let now = now();
        if let Some(map) = &mut core.pending {
            map.retain(|_, item| now.saturating_sub(item.at) < 60_000);
        }
        core.bytes = 0;
        (
            core.events.drain(..).collect::<Vec<_>>(),
            GENERATION.load(Ordering::SeqCst),
        )
    };
    for event in events {
        if event.generation != generation || !ENABLED.load(Ordering::Acquire) {
            continue;
        }
        let mut value = json!({"id":event.id,"atMs":event.at,"headers":event.headers,"bodyBytesKnown":event.kind=="request" && event.size.is_some(),"bodyBytes":event.size.unwrap_or(0),"bodyTruncated":event.truncated});
        if event.kind == "response" {
            value["bodyScope"] = "qt-unread-buffer".into();
        }
        if let Some(bytes) = event.body {
            match String::from_utf8(bytes) {
                Ok(text) => value["body"] = text.into(),
                Err(_) => value["bodyTruncated"] = true.into(),
            }
        }
        if event.kind == "request" {
            value["url"] = event.url.into();
            value["method"] = event.method.into();
            value["transport"] = "hgsdk-qt".into();
        } else {
            if let Some(status) = event.status {
                value["status"] = status.into();
            }
            if let Some(error) = event.error {
                value["error"] = error.into();
            }
        }
        if crate::plugin::network::dispatch(event.kind, value).is_err() {
            INVALID.fetch_add(1, Ordering::Relaxed);
        }
    }
}
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    match action {
        "start" => start(payload),
        "stop" => stop(),
        "status" => Ok(status()),
        _ => bail!("unknown HGSDK capture action"),
    }
}
