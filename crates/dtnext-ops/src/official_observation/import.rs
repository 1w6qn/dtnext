use super::{
    classify, project_payload, Availability, Direction, Method, Payload, Protocol, SafeRecord,
    Serializer, Source, State, TcpContext, TcpMeta, MAX_RECORDS,
};
use serde_json::Value;

pub fn import_document(raw: &Value) -> Vec<SafeRecord> {
    let entries = raw
        .as_array()
        .or_else(|| raw["records"].as_array())
        .or_else(|| {
            (raw["source"] == "dtnext-network"
                && raw["httpRedacted"] == true
                && raw["redacted"] == true)
                .then(|| raw["entries"].as_array())
                .flatten()
        });
    if let Some(rows) = entries {
        rows.iter()
            .take(MAX_RECORDS)
            .filter_map(project_import)
            .collect()
    } else {
        project_import(raw).into_iter().collect()
    }
}

pub fn project_import(raw: &Value) -> Option<SafeRecord> {
    if let Ok(mut record) = serde_json::from_value::<SafeRecord>(raw.clone()) {
        record.source = Source::Imported;
        return record.checked();
    }
    let mut record = import_envelope(raw)?;
    match raw["kind"].as_str()? {
        "http" => import_http(&mut record, raw)?,
        "tcp" => import_tcp(&mut record, &raw["tcp"])?,
        _ => return None,
    }
    record.checked()
}

fn import_envelope(raw: &Value) -> Option<SafeRecord> {
    let seq = raw["seq"].as_u64()?;
    let updated_seq = raw["updatedSeq"].as_u64().unwrap_or(seq);
    let at_ms = raw["startedAtMs"].as_u64()?;
    Some(SafeRecord {
        seq,
        updated_seq,
        at_ms,
        source: Source::Imported,
        protocol: Protocol::Http,
        state: State::Pending,
        duration_ms: raw["durationMs"].as_u64(),
        status: raw["status"].as_u64().and_then(|n| u16::try_from(n).ok()),
        method: None,
        route: None,
        tcp: None,
        request: Payload::default(),
        response: Payload::default(),
    })
}

fn import_http(record: &mut SafeRecord, raw: &Value) -> Option<()> {
    let method = Method::parse(raw["method"].as_str()?)?;
    let route = classify(raw["url"].as_str()?, method)?;
    record.method = Some(method);
    record.route = Some(route);
    record.protocol = route.protocol();
    record.state = match raw["state"].as_str()? {
        "pending" => State::Pending,
        "complete" => State::Complete,
        "error" => State::Error,
        "timeout" => State::Timeout,
        "stopped" => State::Stopped,
        _ => return None,
    };
    let payload = |name: &str, request: bool| {
        let body = &raw[name];
        project_payload(
            route,
            request,
            body["body"].as_str(),
            body["bodyBytes"].as_u64(),
            body["bodyTruncated"].as_bool().unwrap_or(false),
        )
    };
    record.request = payload("request", true);
    record.response = payload("response", false);

    Some(())
}

fn import_tcp(record: &mut SafeRecord, tcp: &Value) -> Option<()> {
    if tcp["stage"] != "application" || tcp["event"] != "data" {
        return None;
    }
    let serializer = match tcp["source"].as_str()? {
        "ServerNetMsgSerializer" => Serializer::Server,
        "LongServiceNetMsgSerializer" => Serializer::LongService,
        _ => return None,
    };
    let direction = match tcp["direction"].as_str()? {
        "send" => Direction::Send,
        "receive" => Direction::Receive,
        _ => return None,
    };
    let (main, _) = tcp["messageType"].as_str()?.split_once(':')?;
    record.protocol = Protocol::Tcp;
    record.state = State::Observed;
    record.status = None;
    record.duration_ms = None;
    let meta = TcpMeta {
        serializer,
        context: (tcp["protocolContext"] == "autochess-irrp").then_some(TcpContext::AutoChessIrrp),
        direction,
        main: main.parse().ok()?,
        sub: None,
        bytes: tcp["byteLength"].as_u64()?,
        decoded: false,
    }
    .checked()?;
    if let Some(field) = meta.decode(tcp["payloadHex"].as_str(), tcp["payloadTruncated"] == true) {
        record.request = Payload {
            bytes: Some(meta.bytes),
            availability: Availability::Projected,
            fields: vec![field],
        };
    }
    record.tcp = Some(meta);

    Some(())
}
