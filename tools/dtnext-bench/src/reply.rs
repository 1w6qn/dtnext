//! 成功响应的可选业务门槛；测量只到收齐线上的响应体，校验开销不算服务延迟。
use std::io::Read;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use flate2::read::GzDecoder;
use http_body_util::BodyExt;
use hyper::{body::Incoming, header::CONTENT_ENCODING, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Assertion {
    Equals { pointer: String, value: Value },
    Object { pointer: String },
    NonemptyObject { pointer: String },
    Integer { pointer: String },
}

impl Assertion {
    fn pointer(&self) -> &str {
        match self {
            Self::Equals { pointer, .. }
            | Self::Object { pointer }
            | Self::NonemptyObject { pointer }
            | Self::Integer { pointer } => pointer,
        }
    }

    pub(super) fn validate(&self) -> bool {
        self.pointer().starts_with('/')
            && self.pointer().len() <= 256
            && !self.pointer().chars().any(char::is_control)
    }

    fn matches(&self, doc: &Value) -> bool {
        doc.pointer(self.pointer()).is_some_and(|actual| match self {
            Self::Equals { value, .. } => actual == value,
            Self::Object { .. } => actual.is_object(),
            Self::NonemptyObject { .. } => actual.as_object().is_some_and(|v| !v.is_empty()),
            Self::Integer { .. } => actual.is_i64() || actual.is_u64(),
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Failure {
    InvalidRequest,
    Transport,
    Timeout,
    Http,
    Business,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Failures {
    invalid_request: u64,
    transport: u64,
    timeout: u64,
    http: u64,
    business: u64,
}

impl Failures {
    pub(super) fn total(self) -> u64 {
        self.invalid_request + self.transport + self.timeout + self.http + self.business
    }

    pub(super) fn add(&mut self, kind: Failure) {
        match kind {
            Failure::InvalidRequest => self.invalid_request += 1,
            Failure::Transport => self.transport += 1,
            Failure::Timeout => self.timeout += 1,
            Failure::Http => self.http += 1,
            Failure::Business => self.business += 1,
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.invalid_request += other.invalid_request;
        self.transport += other.transport;
        self.timeout += other.timeout;
        self.http += other.http;
        self.business += other.business;
    }
}

#[derive(Clone, Copy)]
enum Encoding {
    Identity,
    Gzip,
    Unsupported,
}

pub(super) struct Received {
    pub(super) at: Instant,
    encoding: Encoding,
    body: Option<Bytes>,
}

impl Received {
    pub(super) async fn read(response: Response<Incoming>, checked: bool) -> Result<Self, Failure> {
        if !response.status().is_success() {
            return Err(Failure::Http);
        }
        let encoding = match response.headers().get(CONTENT_ENCODING) {
            None => Encoding::Identity,
            Some(v) if v.as_bytes().eq_ignore_ascii_case(b"identity") => Encoding::Identity,
            Some(v) if v.as_bytes().eq_ignore_ascii_case(b"gzip") => Encoding::Gzip,
            Some(_) => Encoding::Unsupported,
        };
        let mut body = response.into_body();
        let mut bytes = BytesMut::new();
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| Failure::Transport)?;
            if checked {
                let Some(data) = frame.data_ref() else { continue; };
                if data.len() > MAX_BODY - bytes.len() {
                    return Err(Failure::Business);
                }
                bytes.extend_from_slice(data);
            }
        }
        Ok(Self {
            at: Instant::now(),
            encoding,
            body: checked.then(|| bytes.freeze()),
        })
    }

    pub(super) fn verify(&self, checks: &[Assertion]) -> Result<(), Failure> {
        let Some(raw) = &self.body else {
            return Ok(());
        };
        let decoded;
        let data: &[u8] = match self.encoding {
            Encoding::Identity => raw,
            Encoding::Gzip => {
                let mut bytes = Vec::new();
                GzDecoder::new(raw.as_ref())
                    .take((MAX_BODY + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Failure::Business)?;
                if bytes.len() > MAX_BODY {
                    return Err(Failure::Business);
                }
                decoded = bytes;
                &decoded
            }
            Encoding::Unsupported => return Err(Failure::Business),
        };
        let doc: Value = dtnext_json::from_slice(data).map_err(|_| Failure::Business)?;
        if !doc.is_object()
            || doc["ok"].as_bool() == Some(false)
            || doc["result"].as_i64().is_some_and(|code| code != 0)
            || !checks.iter().all(|check| check.matches(&doc))
        {
            return Err(Failure::Business);
        }
        Ok(())
    }
}
