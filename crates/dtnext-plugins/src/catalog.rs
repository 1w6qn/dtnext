//! Signed data-only client plugins. The wire format has no executable fields.
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::Path;

pub const ENDPOINT: &str = "/dtnext/plugins/v1/catalog";
pub const ENVELOPE_LIMIT: usize = 64 * 1024;
pub(crate) const PAYLOAD_LIMIT: usize = 32 * 1024;
const DOMAIN: &[u8] = b"DoctorateNext/client-plugin-catalog/v1\0";

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub format: u32,
    pub generation: u64,
    pub expires_at: u64,
    pub plugins: Vec<Plugin>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Plugin {
    Notice {
        id: String,
        title: String,
        lines: Vec<String>,
    },
}

impl Plugin {
    pub fn id(&self) -> &str {
        match self {
            Self::Notice { id, .. } => id,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

pub struct Verified {
    pub catalog: Catalog,
    pub digest: String,
    pub publisher: String,
}

pub(crate) fn require(valid: bool, error: &'static str) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, error).into())
    }
}

fn valid_text(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= max
        && s.chars().all(|c| {
            !c.is_control() && !matches!(c,'<'|'>'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}

pub fn valid_id(id: &str) -> bool {
    let Some((&first, rest)) = id.as_bytes().split_first() else {
        return false;
    };
    id.len() <= 48
        && first.is_ascii_lowercase()
        && rest.iter().all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn valid_expiry(expires_at: u64, now: u64) -> bool {
    (1..=7 * 86_400).contains(&expires_at.saturating_sub(now))
}

fn validate(c: &Catalog, now: u64) -> Result<()> {
    require(c.format == 1, "unsupported catalog format")?;
    require(
        (1..=(1u64 << 53) - 1).contains(&c.generation),
        "invalid catalog generation",
    )?;
    require(
        valid_expiry(c.expires_at, now),
        "expired catalog or expiry beyond seven days",
    )?;
    require(c.plugins.len() <= 12, "too many plugins")?;
    let mut ids = std::collections::BTreeSet::new();
    for p in &c.plugins {
        require(
            valid_id(p.id()) && ids.insert(p.id()),
            "invalid or duplicate plugin id",
        )?;
        match p {
            Plugin::Notice { title, lines, .. } => {
                require(valid_text(title, 48), "invalid notice title")?;
                require(
                    (1..=6).contains(&lines.len()) && lines.iter().all(|s| valid_text(s, 180)),
                    "invalid notice lines",
                )?;
            }
        }
    }
    Ok(())
}

pub fn now() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

pub fn read_limited(mut reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut out)?;
    require(out.len() <= limit, "plugin file exceeds its size limit")?;
    Ok(out)
}

pub fn raw_public_key(path: &Path) -> Result<[u8; 32]> {
    let bytes = read_limited(std::fs::File::open(path)?, 32)?;
    bytes.try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a 32-byte raw Ed25519 public key",
        )
        .into()
    })
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn open(domain: &[u8], bytes: &[u8], public_key: &[u8; 32]) -> Result<Vec<u8>> {
    require(bytes.len() <= ENVELOPE_LIMIT, "oversized catalog envelope")?;
    let envelope: Envelope = serde_json::from_slice(bytes)?;
    let payload = STANDARD.decode(envelope.payload)?;
    require(payload.len() <= PAYLOAD_LIMIT, "oversized catalog payload")?;
    let signature = STANDARD.decode(envelope.signature)?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(&[domain, &payload].concat(), &signature)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "catalog signature does not match the pinned key",
            )
        })?;
    Ok(payload)
}

pub fn verify(bytes: &[u8], public_key: &[u8; 32], at: u64) -> Result<Verified> {
    let payload = open(DOMAIN, bytes, public_key)?;
    let catalog = serde_json::from_slice(&payload)?;
    validate(&catalog, at)?;
    Ok(Verified {
        catalog,
        digest: sha256(&payload),
        publisher: sha256(public_key),
    })
}

pub fn generate_key() -> Result<(Vec<u8>, [u8; 32])> {
    let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| io::Error::other("Ed25519 key generation failed"))?;
    let public = key_pair(key.as_ref())?
        .public_key()
        .as_ref()
        .try_into()
        .expect("Ed25519 public key length");
    Ok((key.as_ref().to_vec(), public))
}

fn key_pair(pkcs8: &[u8]) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(pkcs8).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid Ed25519 PKCS#8 signing key",
        )
        .into()
    })
}

pub fn sign(payload_json: &[u8], pkcs8: &[u8], at: u64) -> Result<Vec<u8>> {
    require(
        payload_json.len() <= PAYLOAD_LIMIT,
        "oversized catalog payload",
    )?;
    let catalog: Catalog = serde_json::from_slice(payload_json)?;
    validate(&catalog, at)?;
    seal(DOMAIN, &serde_json::to_vec(&catalog)?, pkcs8)
}

pub(crate) fn seal(domain: &[u8], payload: &[u8], pkcs8: &[u8]) -> Result<Vec<u8>> {
    require(payload.len() <= PAYLOAD_LIMIT, "oversized signed payload")?;
    let signature = key_pair(pkcs8)?.sign(&[domain, payload].concat());
    let bytes = serde_json::to_vec(&Envelope {
        payload: STANDARD.encode(payload),
        signature: STANDARD.encode(signature.as_ref()),
    })?;
    require(bytes.len() <= ENVELOPE_LIMIT, "oversized catalog envelope")?;
    Ok(bytes)
}
