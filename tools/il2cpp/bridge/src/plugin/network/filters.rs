use super::redaction::redact_url;
use super::*;

pub(super) fn preview(value: &str, max: usize) -> &str {
    let mut end = value.len().min(max);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

pub(super) fn payload_bytes(e: &Entry) -> usize {
    e.request.body.as_ref().map_or(0, String::len)
        + e.response.body.as_ref().map_or(0, String::len)
        + e.tcp
            .as_ref()
            .and_then(|t| t.payload_hex.as_ref())
            .map_or(0, String::len)
}

pub(super) fn summary(e: &Entry) -> Value {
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

pub(super) fn matches_filter(e: &Entry, filter: &str) -> bool {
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

pub(super) fn boolean_option(p: &Value, key: &str, default: bool) -> Result<bool> {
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

pub(super) fn tcp_observation(p: &Value, capture: bool, limit: usize) -> Result<TcpObservation> {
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

pub(super) fn integer_option(p: &Value, key: &str, default: usize, min: usize, max: usize) -> Result<usize> {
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

pub(super) fn bounded_string(p: &Value, key: &str, max: usize) -> Result<String> {
    let s = p[key].as_str().context(format!("{key} is required"))?;
    if s.is_empty() || s.len() > max {
        bail!("{key} is empty or exceeds limit");
    }
    Ok(s.into())
}
