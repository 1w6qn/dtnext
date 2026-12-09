mod extract;
mod inspect;
pub(crate) use dtnext_unityfs as unityfs;

pub(crate) use extract::extract;
pub(crate) use inspect::{list, scan};

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

pub(crate) fn collect_dat_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        bail!("input path does not exist: {}", path.display());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(path).with_context(|| format!("read dir {}", path.display()))? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("dat") {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

pub(crate) fn read_dat_entry(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip =
        zip::ZipArchive::new(file).with_context(|| format!("zip open {}", path.display()))?;
    if zip.len() == 0 {
        bail!("empty zip: {}", path.display());
    }
    let mut entry = zip.by_index(0)?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn kind_of(script: &[u8]) -> &'static str {
    if script.len() > 132 {
        let off = u32::from_le_bytes(script[128..132].try_into().unwrap()) as usize;
        if (4..=4096).contains(&off) && 128 + off < script.len() {
            return "signed+fbo";
        }
        return "signed+other";
    }
    if script.first() == Some(&b'{') {
        return "json";
    }
    "short"
}

pub(crate) fn load_hot_update(path: &Path) -> Result<std::collections::HashMap<String, u64>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("read hot update list {}", path.display()))?;
    let json: serde_json::Value =
        dtnext_json::from_str(&text).context("parse hot update list json")?;
    let ab = json
        .get("abInfos")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("hot update list has no abInfos"))?;
    let mut map = std::collections::HashMap::new();
    for item in ab {
        let name = match item.get("name").and_then(|v| v.as_str()) {
            Some(v) => v,
            None => continue,
        };
        let cid = item.get("cid").and_then(|v| v.as_u64());
        if let (Some(cid), Some(md5)) = (cid, md5_from_bundle_name(name)) {
            map.insert(md5.to_string(), cid);
        }
    }
    Ok(map)
}

fn md5_from_bundle_name(name: &str) -> Option<&str> {
    let stem = name.strip_prefix("anon/").unwrap_or(name);
    let stem = stem.strip_suffix(".bin").unwrap_or(stem);
    Some(stem)
}

pub(crate) fn dat_md5(dat: &Path) -> Option<String> {
    let stem = dat.file_stem()?.to_string_lossy().to_string();
    Some(stem.strip_prefix("anon_").unwrap_or(&stem).to_string())
}
