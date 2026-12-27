use super::Platform;
use crate::{
    tool_catalog::{DesktopBundle, RELEASE_CHECKSUMS as SUMS, RELEASE_MANIFEST as MANIFEST},
    version_stamp::digest,
};
use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MANIFEST_LIMIT: u64 = 1024 * 1024;

pub(super) struct Package {
    pub(super) path: PathBuf,
    pub(super) sha256: String,
    pub(super) manifest: Value,
    checksum: String,
}

pub(super) fn package_name(platform: &str, label: &str) -> String {
    let ext = if platform.starts_with("windows-") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("dtnext-{label}-{platform}.{ext}")
}

fn collect_files(stage: &Path, dir: &Path, files: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_files(stage, &path, files)?;
        } else {
            ensure!(kind.is_file(), "发布目录含非常规文件 {}", path.display());
            let name = path
                .strip_prefix(stage)?
                .to_str()
                .context("发布路径不是 UTF-8")?;
            files.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
        }
    }
    Ok(())
}

fn write_zip(output: &mut File, stage: &Path, files: &[String]) -> Result<()> {
    let mut zip = ZipWriter::new(output);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(9));
    for name in files {
        zip.start_file(name, options)?;
        io::copy(&mut File::open(stage.join(name))?, &mut zip)?;
    }
    zip.finish()?;
    Ok(())
}

fn write_tar(output: &mut File, stage: &Path, files: &[String], manifest: &Value) -> Result<()> {
    let mut tar = tar::Builder::new(GzEncoder::new(output, Compression::default()));
    let components = manifest["components"]
        .as_array()
        .context("缺少发布组件清单")?;
    for name in files {
        let file = File::open(stage.join(name))?;
        let mut header = tar::Header::new_ustar();
        header.set_path(name)?;
        // set_path 会移除开头的 ./，使用 ustar 前缀保留发行包内的原路径。
        let prefix = &mut header.as_ustar_mut().unwrap().prefix;
        if prefix[0] == 0 {
            prefix[0] = b'.';
        }
        header.set_metadata(&file.metadata()?);
        let executable = components.iter().any(|row| row["file"] == name.as_str());
        header.set_mode(if executable { 0o755 } else { 0o644 });
        header.set_cksum();
        tar.append(&header, file)?;
    }
    tar.into_inner()?.finish()?;
    Ok(())
}

fn write_checksums(root: &Path, manifest: &Value, files: &[String]) -> Result<()> {
    // 组件在暂存或组装时已按实际文件计算过摘要。
    let components = manifest["components"].as_array().context("缺少组件清单")?;
    let mut sums = Vec::with_capacity(files.len());
    for path in files {
        let computed;
        let hash = match components.iter().find(|row| row["file"] == path.as_str()) {
            Some(row) => row["sha256"].as_str().context("缺少组件摘要")?,
            None => {
                computed = digest(&root.join(path))?.1;
                &computed
            }
        };
        sums.push(format!("{hash}  {path}\n"));
    }
    sums.sort_unstable();
    let mut output = io::BufWriter::new(File::create_new(root.join(SUMS))?);
    for line in sums {
        output.write_all(line.as_bytes())?;
    }
    output.flush()?;
    Ok(())
}

pub(super) fn write(stage_files: impl FnOnce(&Path) -> Result<Value>) -> Result<()> {
    let out = std::env::current_dir()?.join("target/release-out");
    fs::create_dir_all(&out)?;
    let stage = crate::scratch_dir("release-stage-")?;
    let root = stage.path();
    let manifest = stage_files(root)?;
    let platform = manifest["platform"].as_str().context("缺少发布平台")?;
    let label = manifest["release"].as_str().context("缺少发布版本")?;
    let name = package_name(platform, label);
    writeln!(File::create_new(root.join(MANIFEST))?, "{manifest:#}")?;

    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    write_checksums(root, &manifest, &files)?;
    files.push(SUMS.to_owned());
    files.sort_unstable();

    if let Ok(bundle) = DesktopBundle::parse(platform) {
        super::desktop::verify_inventory(
            bundle,
            &manifest,
            files.iter().map(String::as_str).collect(),
        )?;
    }
    let mut archive = NamedTempFile::new_in(&out)?;
    if platform.starts_with("windows-") {
        write_zip(archive.as_file_mut(), root, &files)?;
    } else {
        write_tar(archive.as_file_mut(), root, &files, &manifest)?;
    }
    let checksum = digest(archive.path())?.1;
    let path = out.join(&name);
    archive.persist(&path)?;
    fs::write(
        out.join(format!("{name}.sha256")),
        format!("{checksum}  {name}\n"),
    )?;
    println!("{}", path.display());
    Ok(())
}

fn parse_manifest(size: u64, reader: impl Read) -> Result<Value> {
    ensure!(size <= MANIFEST_LIMIT, "发布清单超过 1 MiB");
    let mut data = Vec::new();
    reader.take(size + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 == size, "发布清单大小不符");
    Ok(serde_json::from_slice(&data)?)
}

pub(super) fn zip_index(zip: &ZipArchive<File>, path: &str) -> Result<usize> {
    match (
        zip.index_for_name(path),
        zip.index_for_name(&format!("./{path}")),
    ) {
        (Some(i), None) | (None, Some(i)) => Ok(i),
        (None, None) => bail!("发布包缺少 {path}"),
        (Some(_), Some(_)) => bail!("发布包重复包含 {path}"),
    }
}

fn zip_manifest(file: File) -> Result<Value> {
    let mut zip = ZipArchive::new(file)?;
    let index = zip_index(&zip, MANIFEST)?;
    let entry = zip.by_index(index)?;
    ensure!(entry.is_file(), "发布清单必须是常规文件");
    let manifest = parse_manifest(entry.size(), entry)?;

    // zip 2 会合并同名条目，与 ZIP 目录尾记录中的原始条目数比对。
    let count = zip.len();
    let footer_len = 22 + zip.comment().len() as i64;
    let mut file = zip.into_inner();
    file.seek(SeekFrom::End(-footer_len))?;
    let mut footer = [0; 22];
    file.read_exact(&mut footer)?;
    ensure!(
        footer.starts_with(b"PK\x05\x06")
            && usize::from(u16::from_le_bytes([footer[10], footer[11]])) == count,
        "ZIP 目录含重复文件或条目数不符"
    );
    Ok(manifest)
}

fn tar_manifest(file: File) -> Result<Value> {
    let mut archive = tar::Archive::new(GzDecoder::new(BufReader::new(file)));
    let mut manifest = None;
    for entry in archive.entries()? {
        let entry = entry?;
        let name = entry.path_bytes();
        if name.strip_prefix(b"./").unwrap_or(&name) == MANIFEST.as_bytes() {
            ensure!(manifest.is_none(), "发布清单重复");
            ensure!(
                entry.header().entry_type().is_file(),
                "发布清单必须是常规文件"
            );
            manifest = Some(parse_manifest(entry.size(), entry)?);
        }
    }
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    manifest.context("缺少发布清单")
}

pub(super) fn read(dir: &Path, platform: &str, label: &str, commit: &str) -> Result<Package> {
    let name = package_name(platform, label);
    let path = dir.join(&name);
    let checksum = fs::read_to_string(dir.join(format!("{name}.sha256")))
        .with_context(|| format!("读取 {name}.sha256 失败"))?;
    let sha256 = digest(&path)?.1;
    let expected = format!("{sha256}  {name}");
    ensure!(checksum.trim() == expected, "SHA-256 不符 {name}");
    let file = File::open(&path)?;
    let manifest = if platform.starts_with("windows-") {
        zip_manifest(file)
    } else {
        tar_manifest(file)
    }
    .with_context(|| format!("读取 {name} 发布清单失败"))?;
    ensure!(
        manifest["schema"] == 1
            && manifest["release"] == label
            && manifest["commit"] == commit
            && manifest["dirty"] == false
            && manifest["platform"] == platform,
        "构建来源不符 {name}"
    );
    Ok(Package {
        path,
        sha256,
        manifest,
        checksum: expected,
    })
}

pub(super) fn verify(dir: &Path, tag: &str, commit: &str) -> Result<()> {
    let core = read(dir, Platform::Core.id(), tag, commit)?;
    let gpui = read(dir, Platform::Gpui.id(), tag, commit)?;
    let parts = [
        (Platform::Core.id(), &core.sha256),
        (Platform::Gpui.id(), &gpui.sha256),
    ];
    let mut sums = Vec::new();
    for &(platform, _) in super::PUBLIC_RELEASES {
        if platform == Platform::Core.id() {
            sums.push(core.checksum.clone());
            continue;
        }
        let package = read(dir, platform, tag, commit)?;
        if let Ok(bundle) = DesktopBundle::parse(platform) {
            for (part, hash) in parts {
                ensure!(
                    package.manifest["sources"][part]["sha256"] == hash.as_str(),
                    "{platform} 来源包 {part} 不匹配"
                );
            }
            let archive = ZipArchive::new(File::open(&package.path)?)?;
            super::desktop::verify_inventory(
                bundle,
                &package.manifest,
                archive.file_names().collect(),
            )?;
        }
        sums.push(package.checksum);
    }
    fs::write(dir.join(SUMS), sums.join("\n") + "\n")?;
    Ok(())
}
