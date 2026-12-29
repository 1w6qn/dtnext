use super::*;

pub(super) fn read_frame(reader: &mut impl BufRead) -> io::Result<Option<Result<String>>> {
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

pub(super) fn send(writer: &mut impl Write, message: &Value) -> Result<()> {
    let encoded = serde_json::to_vec(message)?;
    if encoded.len() > MAX_OUTPUT_BYTES {
        bail!("MCP output exceeded its bounded frame limit");
    }
    writer.write_all(&encoded)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

pub(super) fn result(id: &Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}

pub(super) fn error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":bounded_error(&message.into())}})
}

pub(super) fn bounded_error(message: &str) -> String {
    if message.len() <= 16384 {
        return message.to_owned();
    }
    let mut end = 16384;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [diagnostic truncated]", &message[..end])
}

pub(super) fn valid_id(id: &Value) -> bool {
    id.is_string() || id.as_i64().is_some() || id.as_u64().is_some()
}

pub(super) fn params<'a>(message: &'a Value, allowed: &[&str]) -> Result<&'a serde_json::Map<String, Value>> {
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
