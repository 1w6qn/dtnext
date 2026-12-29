use super::redaction::decode_form;
use super::*;

pub(super) fn directory() -> PathBuf {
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

pub(super) fn local_export_path(raw: &str) -> Result<PathBuf> {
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

pub(super) fn export_to(shared: &Arc<Mutex<Store>>, format: &str, payload: &Value) -> Result<Value> {
    if !matches!(format, "har" | "json") {
        bail!("export format must be har or json");
    }
    let (directory, target) = configured_export_path(payload, format)?;
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.export.busy {
        bail!("network export is already running");
    }
    s.expire(super::super::recording::now_ms());
    let snapshot: Vec<_> = s.entries.iter().cloned().collect();
    let target = target.unwrap_or_else(|| {
        directory.join(format!(
            "network-{}-{}-{}.{}",
            std::process::id(),
            super::super::recording::now_ms(),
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
