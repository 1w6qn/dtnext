use super::{archive, components, git, provenance};
use crate::artifacts::digest;
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io,
    path::Path,
};
use zip::ZipArchive;

fn copy_entry(zip: &mut ZipArchive<File>, stage: &Path, path: &str) -> Result<()> {
    // 只使用仓库清单中的相对路径，不能把压缩包内的文件名当作解压目标。
    let index = archive::zip_index(zip, path)?;
    let mut entry = zip.by_index(index)?;
    ensure!(entry.is_file() && entry.size() > 0, "无效组件 {path}");
    let dest = stage.join(path);
    fs::create_dir_all(dest.parent().unwrap())?;
    let size = io::copy(&mut entry, &mut File::create_new(&dest)?)?;
    ensure!(size == entry.size(), "组件长度不符 {path}");
    Ok(())
}

fn runtime(stage: &Path, commit: &str) -> Result<()> {
    // 固定到同一提交，避免把开发机的本地配置、存档或缓存打进包里。
    for file in [
        "LICENSE",
        "NOTICE.md",
        "THIRD_PARTY.md",
        "config/dtnext.toml",
        "config/resources.toml",
        "tools/gpui/vendor/proc-macro-error2/DTNEXT-PATCH.md",
        "tools/gpui/vendor/proc-macro-error2/LICENSE-APACHE",
        "tools/gpui/vendor/proc-macro-error2/LICENSE-MIT",
        "tools/xtask/desktop/start-gui.vbs",
        "tools/xtask/desktop/README.txt",
    ] {
        let bytes = git(&["cat-file", "blob", &format!("{commit}:{file}")])?;
        ensure!(!bytes.is_empty(), "缺少桌面运行文件 {file}");
        let dest = stage.join(file.strip_prefix("tools/xtask/desktop/").unwrap_or(file));
        fs::create_dir_all(dest.parent().unwrap())?;
        if file.ends_with(".vbs") {
            // Windows Script Host 依赖 BOM 识别中文提示。
            let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
            let utf16: Vec<u8> = std::iter::once(0xfeff)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            fs::write(dest, utf16)?;
        } else {
            fs::write(dest, bytes)?;
        }
    }
    Ok(())
}

pub(super) fn assemble(dir: &Path, management: bool) -> Result<()> {
    let (label, commit, _) = provenance()?;
    let (core, bundle) = if management {
        ("windows-x64-service", "windows-x64-management")
    } else {
        ("windows-x64-core", "windows-x64-desktop")
    };
    let mut manifest = json!({
        "schema":1,"release":label,"commit":commit,"dirty":false,"platform":bundle,
        "builtAt":Utc::now().to_rfc3339(),"sources":{},"components":[],
    });
    archive::write(&mut manifest, |stage, manifest| {
        for platform in [core, "windows-x64-gpui"] {
            let part = archive::read(dir, platform, &label, &commit)?;
            manifest["sources"][platform] =
                json!({"sha256":part.sha256,"rustc":part.manifest["rustc"]});
            let mut zip = ZipArchive::new(File::open(&part.path)?)?;
            let rows = part.manifest["components"]
                .as_array()
                .context("缺少组件清单")?;
            for component in components(platform, true)? {
                let path = &component.path;
                let id = &component.id;
                let mut matches = rows.iter().filter(|row| row["id"] == id.as_str());
                let row = matches
                    .next()
                    .with_context(|| format!("清单缺少组件 {id}"))?;
                ensure!(
                    matches.next().is_none() && row["file"] == path.as_str(),
                    "无效的组件清单 {id}"
                );
                let sidecar = format!("{path}.version.json");
                copy_entry(&mut zip, stage, path)?;
                copy_entry(&mut zip, stage, &sidecar)?;
                let stamp: Value = serde_json::from_reader(File::open(stage.join(sidecar))?)?;
                let (size, sha) = digest(&stage.join(path))?;
                ensure!(
                    stamp["schema"] == 1
                        && stamp["id"] == id.as_str()
                        && stamp["release"] == label
                        && stamp["commit"] == commit
                        && stamp["dirty"] == false
                        && stamp["size"] == size
                        && stamp["sha256"] == sha,
                    "桌面组件来源或哈希不符 {id}"
                );
                for key in [
                    "sha256", "release", "commit", "dirty", "version", "target", "profile", "size",
                ] {
                    ensure!(
                        !stamp[key].is_null() && stamp[key] == row[key],
                        "组件 {id} 的 {key} 与清单不符"
                    );
                }
                manifest["components"]
                    .as_array_mut()
                    .unwrap()
                    .push(row.clone());
            }
        }
        runtime(stage, &commit)
    })
}
