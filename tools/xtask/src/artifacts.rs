use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

fn source() -> (Option<String>, bool) {
    let commit = crate::git_head().ok();
    let clean = commit.is_some()
        && crate::git(&["status", "--porcelain", "--untracked-files=normal"])
            .is_ok_and(|status| status.is_empty());
    (commit, !clean)
}

fn stamp(id: &str, path: &Path, version: &str, commit: Option<&str>, dirty: bool) -> Result<()> {
    let (data, [stamp, sidecar]) =
        crate::version_stamp::local(Path::new("."), id, path, version, commit, dirty)?;
    fs::create_dir_all(stamp.parent().context("缺少版本目录")?)?;
    for dest in [stamp, sidecar] {
        let mut file = NamedTempFile::new_in(dest.parent().context("缺少产物目录")?)?;
        writeln!(file, "{data}")?;
        file.persist(dest)?;
    }
    Ok(())
}

type Binaries = BTreeMap<String, PathBuf>;

#[derive(Default)]
struct Artifacts {
    binaries: Binaries,
    rebuilt: BTreeMap<&'static str, (PathBuf, String)>,
}

impl Artifacts {
    fn read(output: impl BufRead) -> Result<Self> {
        let mut artifacts = Self::default();
        let bridge = crate::tool_catalog::required("bridge-dll");
        for line in output.lines() {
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
                Some("compiler-artifact") => artifacts.record(&event, bridge.name()),
                _ => {}
            }
        }
        Ok(artifacts)
    }

    fn record(&mut self, event: &Value, bridge: &str) {
        let dll = event["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| Path::new(s).ends_with(bridge));
        let paths = event["executable"].as_str().into_iter().chain(dll);
        for path in paths.map(Path::new).filter(|path| path.is_file()) {
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            self.binaries.insert(name.to_owned(), path.to_owned());
            // fresh 产物沿用原构建来源，不能被当前分支覆盖。
            if event["fresh"] == false
                && let Some(tool) = crate::tools().find(|t| t.desktop && t.bin() == name)
                && let Some(version) = event["package_id"]
                    .as_str()
                    .and_then(|s| s.rsplit_once(['@', '#']))
                    .map(|(_, v)| v)
                    .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            {
                self.rebuilt
                    .insert(tool.id, (path.to_owned(), version.to_owned()));
            }
        }
    }

    fn finish(self, (before, dirty): (Option<String>, bool)) -> Binaries {
        if !self.rebuilt.is_empty() {
            let (after, changed) = source();
            let commit = before.filter(|id| Some(id) == after.as_ref());
            let dirty = dirty || changed || commit.is_none();
            for (id, (path, version)) in self.rebuilt {
                if let Err(err) = stamp(id, &path, &version, commit.as_deref(), dirty) {
                    eprintln!("未能记录 {id} 构建来源，仍可通过文件指纹识别。{err:#}");
                }
            }
        }
        self.binaries
    }
}

pub(crate) fn build(cmd: &mut Command, plan: bool, rustc_args: &[&str]) -> Result<Binaries> {
    if !plan {
        cmd.arg("--message-format=json-render-diagnostics");
    }
    if !rustc_args.is_empty() {
        cmd.arg("--").args(rustc_args);
    }
    if plan {
        crate::execute(cmd, true)?;
        return Ok(Binaries::new());
    }
    let before = source();
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .context("无法启动 Cargo 构建")?;
    let artifacts = Artifacts::read(BufReader::new(child.stdout.take().unwrap()));
    let status = child.wait()?;
    let artifacts = artifacts?;
    ensure!(status.success(), "Cargo 构建失败 ({status})");
    Ok(artifacts.finish(before))
}
