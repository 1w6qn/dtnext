use anyhow::{Context, Result, ensure};
use chrono::Utc;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

pub(crate) fn digest(path: &Path) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let size = io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok((size, format!("{:x}", hasher.finalize())))
}

fn source() -> (Option<String>, bool) {
    let git = |args: &[&str]| -> Option<String> {
        let root = std::env::current_dir()
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        let out = Command::new("git")
            .args([
                "-c",
                &format!("safe.directory={root}"),
                "-c",
                "core.safecrlf=false",
            ])
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let commit = git(&["rev-parse", "--verify", "HEAD"]);
    let dirty = commit.is_none()
        || git(&["status", "--porcelain", "--untracked-files=normal"])
            .is_none_or(|s| !s.is_empty());
    (commit, dirty)
}

fn stamp(id: &str, path: &Path, version: &str, commit: Option<&str>, dirty: bool) -> Result<()> {
    let (size, sha256) = digest(path)?;
    let data = json!({
        "schema":1,"id":id,"sha256":sha256,"size":size,"version":version,
        "commit":commit,"dirty":dirty,"builtAt":Utc::now().to_rfc3339()
    });
    let store = Path::new("run/native-gpui/tool-versions/stamps").join(id);
    fs::create_dir_all(&store)?;
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".version.json");
    for dest in [store.join(format!("{sha256}.json")), PathBuf::from(sidecar)] {
        let mut file = NamedTempFile::new_in(dest.parent().context("缺少产物目录")?)?;
        writeln!(file, "{data}")?;
        file.persist(dest)?;
    }
    Ok(())
}

pub(crate) fn build(cmd: &mut Command, plan: bool) -> Result<BTreeMap<String, PathBuf>> {
    let mut bins = BTreeMap::new();
    if plan {
        crate::execute(cmd, true)?;
        return Ok(bins);
    }
    let before = source();
    let mut rebuilt = BTreeMap::new();
    let mut child = cmd
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .spawn()
        .context("无法启动 Cargo 构建")?;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line?;
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            eprintln!("{line}");
            continue;
        };
        match event["reason"].as_str() {
            Some("compiler-message") => {
                if let Some(text) = event["message"]["rendered"].as_str() {
                    eprint!("{text}");
                }
            }
            Some("compiler-artifact") => {
                let dll = event["filenames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| Path::new(s).ends_with("il2cpp_bridge.dll"));
                for path in event["executable"]
                    .as_str()
                    .into_iter()
                    .chain(dll)
                    .map(Path::new)
                {
                    let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if !path.is_file() {
                        continue;
                    }
                    bins.insert(name.to_owned(), path.to_owned());
                    // fresh 产物沿用原构建来源，不能被当前分支覆盖。
                    if event["fresh"] != false {
                        continue;
                    }
                    let Some(tool) = crate::tools().find(|t| t.desktop && t.bin() == name) else {
                        continue;
                    };
                    if let Some(version) = event["package_id"]
                        .as_str()
                        .and_then(|s| s.rsplit_once(['@', '#']))
                        .map(|(_, v)| v)
                        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                    {
                        rebuilt.insert(tool.id, (path.to_owned(), version.to_owned()));
                    }
                }
            }
            _ => {}
        }
    }
    let status = child.wait()?;
    ensure!(status.success(), "Cargo 构建失败 ({status})");
    if !rebuilt.is_empty() {
        let after = source();
        let commit = if before.0 == after.0 {
            before.0.as_deref()
        } else {
            None
        };
        let dirty = before.1 || after.1 || commit.is_none();
        for (id, (path, version)) in rebuilt {
            if let Err(err) = stamp(id, &path, &version, commit, dirty) {
                eprintln!("未能记录 {id} 构建来源，仍可通过文件指纹识别。{err:#}");
            }
        }
    }
    Ok(bins)
}
