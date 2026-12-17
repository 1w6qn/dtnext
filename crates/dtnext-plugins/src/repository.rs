//! Signed metadata for the explicitly managed Lua plugin repository.
use super::catalog::{self as signing, require, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const INDEX: &str = "/dtnext/plugins/repo/v1/index";
pub const OBJECTS: &str = "/dtnext/plugins/repo/v1/objects/";
pub const OBJECT_LIMIT: usize = 6 * 64 * 1024 + 8192;
const DOMAIN: &[u8] = b"DoctorateNext/lua-plugin-repository/v1\0";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub format: u32,
    pub generation: u64,
    pub expires_at: u64,
    pub releases: Vec<Release>,
}

pub type Dependencies = BTreeMap<String, String>;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub id: String,
    pub version: String,
    pub sha256: String,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: Dependencies,
}

pub fn local_id(id: &str) -> bool {
    id.len() > 6 && id.starts_with("local-") && id != "local-service" && signing::valid_id(id)
}

pub fn version(s: &str) -> Option<[u32; 3]> {
    if s.len() > 32 {
        return None;
    }
    let mut parts = s.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let p = parts.next()?;
        if p.is_empty()
            || !p.bytes().all(|b| b.is_ascii_digit())
            || (p.len() > 1 && p.starts_with('0'))
        {
            return None;
        }
        *n = p.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

pub fn validate_dependencies(id: &str, deps: &Dependencies) -> Result<()> {
    require(deps.len() <= 8, "too many Lua package dependencies")?;
    for (name, required) in deps {
        require(
            local_id(name) && name != id && version(required).is_some(),
            "invalid or self-referential Lua package dependency",
        )?;
    }
    Ok(())
}

pub fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Release {
    pub fn verify_bytes(&self, bytes: &[u8]) -> Result<()> {
        require(bytes.len() == self.bytes, "plugin artifact length mismatch")?;
        require(
            signing::sha256(bytes) == self.sha256,
            "plugin artifact digest mismatch",
        )
    }
}

fn validate(index: &Index, at: u64) -> Result<()> {
    require(index.format == 1, "unsupported plugin repository format")?;
    require(index.generation > 0, "invalid repository generation")?;
    require(
        index.expires_at > at && index.expires_at - at <= 7 * 86400,
        "repository index expired or expires beyond seven days",
    )?;
    require(index.releases.len() <= 128, "too many plugin releases")?;
    let mut versions = BTreeSet::new();
    let mut objects = BTreeSet::new();
    for r in &index.releases {
        validate_dependencies(&r.id, &r.dependencies)?;
        require(
            local_id(&r.id)
                && version(&r.version).is_some()
                && valid_hash(&r.sha256)
                && (1..=OBJECT_LIMIT).contains(&r.bytes),
            "invalid repository release",
        )?;
        require(
            versions.insert((&r.id, &r.version)) && objects.insert(&r.sha256),
            "duplicate repository release or artifact",
        )?;
    }
    Ok(())
}

pub fn sign(input: &[u8], key: &[u8], at: u64) -> Result<Vec<u8>> {
    require(
        input.len() <= signing::PAYLOAD_LIMIT,
        "oversized repository index",
    )?;
    let index: Index = serde_json::from_slice(input)?;
    validate(&index, at)?;
    signing::seal(DOMAIN, &serde_json::to_vec(&index)?, key)
}

pub struct Verified {
    pub index: Index,
    pub publisher: String,
    pub digest: String,
}

pub fn verify(bytes: &[u8], pin: &[u8; 32], at: u64) -> Result<Verified> {
    let payload = signing::open(DOMAIN, bytes, pin)?;
    let index = serde_json::from_slice(&payload)?;
    validate(&index, at)?;
    Ok(Verified {
        index,
        publisher: signing::sha256(pin),
        digest: signing::sha256(&payload),
    })
}
