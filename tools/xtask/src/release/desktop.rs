use super::{archive, components, git, provenance};
use crate::{
    tool_catalog::{DESKTOP_INVENTORY_FIELD, DESKTOP_INVENTORY_VERSION, desktop_static_files},
    version_stamp::digest,
};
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
    for file in desktop_static_files() {
        let bytes = git(&["cat-file", "blob", &format!("{commit}:{file}")])?;
        ensure!(!bytes.is_empty(), "缺少桌面运行文件 {file}");
        let dest = stage.join(file);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(dest, bytes)?;
    }
    Ok(())
}

pub(super) fn verify_inventory(manifest: &Value, mut files: Vec<&str>) -> Result<()> {
    ensure!(
        manifest[DESKTOP_INVENTORY_FIELD].as_u64() == Some(DESKTOP_INVENTORY_VERSION),
        "无效的桌面文件清单版本"
    );
    let base = if manifest["platform"] == "windows-x64-management" {
        "windows-x64-service"
    } else {
        "windows-x64-core"
    };
    let mut expected = components(base, true)?;
    expected.extend(components("windows-x64-gpui", true)?);
    let rows = manifest["components"]
        .as_array()
        .context("缺少桌面组件清单")?;
    ensure!(rows.len() == expected.len(), "桌面组件数量不符");
    let mut paths = desktop_static_files().map(str::to_owned).collect::<Vec<_>>();
    paths.extend(["build-manifest.json", "SHA256SUMS.txt"].map(String::from));
    for component in expected {
        ensure!(
            rows.iter()
                .any(|row| row["id"] == component.id && row["file"] == component.path),
            "桌面清单组件不符 {}",
            component.id
        );
        paths.push(format!("{}.version.json", component.path));
        paths.push(component.path);
    }
    paths.sort_unstable();
    files.sort_unstable();
    ensure!(paths == files, "桌面包包含未登记的文件或缺少必要文件");
    Ok(())
}

pub(super) fn assemble(dir: &Path, management: bool, from_core: bool) -> Result<()> {
    let (label, commit, _) = provenance()?;
    let core = if management && !from_core {
        "windows-x64-service"
    } else {
        "windows-x64-core"
    };
    let bundle = if management {
        "windows-x64-management"
    } else {
        "windows-x64-desktop"
    };
    let mut manifest = json!({
        "schema":1,"release":label,"commit":commit,"dirty":false,"platform":bundle,
        "builtAt":Utc::now().to_rfc3339(),"sources":{},"components":[],
        (DESKTOP_INVENTORY_FIELD): DESKTOP_INVENTORY_VERSION,
    });
    archive::write(&mut manifest, |stage, manifest| {
        for platform in [core, "windows-x64-gpui"] {
            let part = archive::read(dir, platform, &label, &commit)?;
            manifest["sources"][platform] = json!({
                "sha256": part.sha256,
                "rustc": part.manifest["rustc"],
                "thirdPartyLicenses": part.manifest["thirdPartyLicenses"]
            });
            let mut zip = ZipArchive::new(File::open(&part.path)?)?;
            let rows = part.manifest["components"]
                .as_array()
                .context("缺少组件清单")?;
            let selection = if management && platform == core {
                "windows-x64-service"
            } else {
                platform
            };
            for component in components(selection, true)? {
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
