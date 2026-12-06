use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug)]
pub struct Release {
    pub id: String,
    pub client: String,
    pub assets: String,
    pub package: PathBuf,
    pub group: String,
    pub directory: PathBuf,
}
#[derive(Deserialize)]
struct Manifest {
    format_version: u32,
    config_keys: Vec<String>,
    package: String,
    client_version: String,
    res_version: String,
    #[serde(default)]
    files: std::collections::BTreeMap<String, String>,
}
pub struct Releases {
    pub all: Vec<Release>,
    pub selected: usize,
    pub rejected: usize,
}

fn safe_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(x) | Prefix::VerbatimDisk(x) if x.to_ascii_uppercase() >= b'D'))
            && path.is_absolute()
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

pub fn local(path: &str) -> Result<PathBuf> {
    let path = Path::new(path.trim());
    ensure!(safe_path(path), "请选择非 C 盘的本地绝对路径。");
    let path = path.canonicalize().context("路径不存在或不可读")?;
    ensure!(safe_path(&path), "路径实际指向 C 盘或网络目录。");
    Ok(path)
}
fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn read_limit(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "文件超过读取上限");
    Ok(bytes)
}
pub fn read_json(path: &Path, limit: u64) -> Result<Value> {
    let bytes = read_limit(path, limit).with_context(|| format!("无法读取 {}", path.display()))?;
    Ok(
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .context("JSON 文件无效")?,
    )
}
pub fn releases(root: &Path) -> Result<Releases> {
    let current = read_json(&root.join("current.json"), 4096)
        .ok()
        .and_then(|v| v["release"].as_str().map(str::to_owned));
    ensure!(root.is_dir(), "资源根路径必须是目录");
    let releases_dir = root.join("releases");
    let folder = match releases_dir.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Releases {
                all: Vec::new(),
                selected: 0,
                rejected: 0,
            });
        }
        metadata => {
            ensure!(metadata?.is_dir(), "releases 必须是普通目录");
            let folder = releases_dir.canonicalize()?;
            ensure!(folder == releases_dir, "releases 目录不能指向其他位置");
            folder
        }
    };
    let mut all = Vec::new();
    let mut rejected = 0;
    for entry in fs::read_dir(&folder)? {
        let Ok(entry) = entry else {
            rejected += 1;
            continue;
        };
        let id = entry.file_name().to_string_lossy().into_owned();
        if !hex64(&id) {
            continue;
        }
        let entry = entry.path();
        let result = read_release(&entry, &id);
        match result {
            Ok(r) => all.push(r),
            Err(_) => rejected += 1,
        }
    }
    all.sort_by(|a, b| b.assets.cmp(&a.assets).then(a.id.cmp(&b.id)));
    // Compare only same-version candidates with the same indexed content package.
    let mut buckets = std::collections::BTreeMap::<_, Vec<usize>>::new();
    for i in 0..all.len() {
        let key = (
            all[i].client.clone(),
            all[i].assets.clone(),
            all[i].package.file_name().map(ToOwned::to_owned),
        );
        let prior = buckets.entry(key).or_default();
        if let Some(j) = prior
            .iter()
            .copied()
            .find(|&j| equivalent_release(&all[i], &all[j]).unwrap_or(false))
        {
            all[i].group = all[j].id.clone();
        } else {
            prior.push(i);
        }
    }
    let selected = all
        .iter()
        .position(|r| Some(&r.id) == current.as_ref())
        .unwrap_or(0);
    Ok(Releases {
        all,
        selected,
        rejected,
    })
}

fn read_release(entry: &Path, id: &str) -> Result<Release> {
    ensure!(entry.symlink_metadata()?.file_type().is_dir());
    let bytes = read_limit(&entry.join("release.json"), 2 * 1024 * 1024)?;
    ensure!(format!("{:x}", Sha256::digest(&bytes)) == id);
    let m: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(m.format_version == 1);
    ensure!(m.package.strip_prefix("pkg/").is_some_and(hex64));
    ensure!(
        (1..=80).contains(&m.res_version.len())
            && m.res_version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    );
    ensure!(
        m.client_version.contains('.')
            && m.client_version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|x| x.is_ascii_digit()))
    );
    let package = entry.join(&m.package).canonicalize()?;
    ensure!(package.starts_with(entry) && package.join("manifest.json").is_file());
    ensure!(entry.join("hot_update_list.json").is_file());
    Ok(Release {
        group: id.to_owned(),
        directory: entry.to_owned(),
        id: id.to_owned(),
        client: m.client_version,
        assets: m.res_version,
        package,
    })
}

fn same_version(a: &Release, b: &Release) -> bool {
    a.client == b.client && a.assets == b.assets && a.package.file_name() == b.package.file_name()
}

fn equivalent_release(a: &Release, b: &Release) -> Result<bool> {
    let (ra, rb) = (&a.directory, &b.directory);
    let manifest = |root: &Path| -> Result<Manifest> {
        Ok(serde_json::from_slice(&read_limit(
            &root.join("release.json"),
            2 * 1024 * 1024,
        )?)?)
    };
    let (a, b) = (manifest(ra)?, manifest(rb)?);
    let keys = |manifest: &Manifest| {
        manifest
            .config_keys
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    if a.format_version != b.format_version || keys(&a) != keys(&b) {
        return Ok(false);
    }
    if a.files.is_empty()
        || a.files.len() != b.files.len()
        || a.files.get("hot_update_list.json").is_none()
        || a.files.get("hot_update_list.json") != b.files.get("hot_update_list.json")
    {
        return Ok(false);
    }
    let mut budget = 16 * 1024 * 1024_u64;
    for (name, hash) in &a.files {
        let Some(other) = b.files.get(name) else {
            return Ok(false);
        };
        if hash == other {
            continue;
        }
        if !name.ends_with(".json") || !hex64(hash) || !hex64(other) {
            return Ok(false);
        }
        let safe = |root: &Path| -> Result<PathBuf> {
            let rel = Path::new(name);
            ensure!(
                rel.components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            );
            let file = root.join(rel).canonicalize()?;
            ensure!(file.starts_with(root) && file.is_file());
            Ok(file)
        };
        let mut values = Vec::new();
        for (root, digest) in [(ra, hash), (rb, other)] {
            let bytes = read_limit(&safe(root)?, budget.min(4 * 1024 * 1024))?;
            budget -= bytes.len() as u64;
            if format!("{:x}", Sha256::digest(&bytes)) != *digest {
                return Ok(false);
            }
            // Preserve parsed JSON type and value semantics, not editorial whitespace.
            let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
            values.push(serde_json::from_slice::<Value>(raw)?);
        }
        if values[0] != values[1] {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Import only immutable, fully checked releases; a matching alias is not copied.
pub(crate) fn import_release(root: &Path, source: &Path) -> Result<String> {
    let id = source
        .file_name()
        .and_then(|id| id.to_str())
        .filter(|id| hex64(id))
        .context("请选择以 64 位 SHA-256 命名、包含 release.json 的完整发布目录")?;
    let row = read_release(source, id)?;
    ensure!(root.is_dir(), "资源根路径必须是目录");
    let folder = root.join("releases");
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("无法新建 releases 目录"),
    }
    let releases_dir = folder.canonicalize()?;
    ensure!(
        releases_dir == root.join("releases"),
        "资源目录指向其他位置"
    );
    let index = releases(root)?;
    if let Some(existing) = index.all.iter().find(|existing| {
        existing.id == id
            || (same_version(existing, &row) && equivalent_release(existing, &row).unwrap_or(false))
    }) {
        return Ok(existing.id.clone());
    }
    let manifest_path = source.join("release.json");
    ensure!(
        manifest_path.canonicalize()? == manifest_path,
        "发布清单不在原目录"
    );
    let bytes = read_limit(&manifest_path, 2 * 1024 * 1024)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        (1..=20_000).contains(&manifest.files.len()),
        "发布文件数无效"
    );
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let stage = releases_dir.join(format!(".desktop-import-{}-{stamp}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<()> {
        let mut remainder = 4 * 1024 * 1024 * 1024_u64;
        for (entry, hash) in manifest.files {
            ensure!(hex64(&hash), "发布文件摘要无效：{entry}");
            let rel = dtnext_data::resources::safe_relative(&entry)?;
            ensure!(entry != "release.json", "发布文件不能覆盖清单");
            let from = source.join(rel);
            ensure!(
                from.canonicalize()? == from && from.symlink_metadata()?.is_file(),
                "发布文件指向目录外：{entry}"
            );
            let file = fs::File::open(&from)?;
            let size = file.metadata()?.len();
            ensure!(
                size <= remainder.min(512 * 1024 * 1024),
                "发布文件超过本机导入限制：{entry}"
            );
            let dest = stage.join(rel);
            fs::create_dir_all(dest.parent().context("发布文件目录无效")?)?;
            let mut out = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dest)?;
            ensure!(
                std::io::copy(&mut file.take(size + 1), &mut out)? == size,
                "发布文件读取期间发生变化：{entry}"
            );
            remainder -= size;
        }
        fs::write(stage.join("release.json"), &bytes)?;
        dtnext_data::resources::verify_release_dir(stage.clone(), id)?;
        let target = releases_dir.join(id);
        ensure!(!target.try_exists()?, "此指纹目录已存在，未覆盖任何文件");
        fs::rename(&stage, target)?;
        Ok(())
    })();
    if result.is_err()
        && stage
            .canonicalize()
            .is_ok_and(|path| path == stage && path.starts_with(&releases_dir))
    {
        let _ = fs::remove_dir_all(&stage);
    }
    result?;
    Ok(id.to_owned())
}

pub fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

pub fn subdirs(repo: &Path, parts: &[&str]) -> Result<PathBuf> {
    let mut parent = repo.to_owned();
    for part in parts {
        let next = parent.join(part);
        match fs::create_dir(&next) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        parent = next.canonicalize()?;
        ensure!(
            parent.is_dir() && parent.starts_with(repo),
            "报告目录不在本仓库中。"
        );
    }
    Ok(parent)
}
pub fn report_dir(repo: &Path, stem: &str) -> Result<PathBuf> {
    let parent = subdirs(repo, &["run", "native-gpui", "reports"])?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = parent.join(format!("{stem}-{stamp}-{}", std::process::id()));
    fs::create_dir(&root)?;
    Ok(root)
}

pub struct Solve<'a> {
    pub stage: &'a str,
    pub roster: &'a Path,
    pub levels: &'a Path,
    pub worker: &'a Path,
    pub scratch: &'a Path,
    pub goal: &'a str,
    pub budget: u16,
    pub seed: i32,
}
pub fn solve_args(r: &Release, s: &Solve) -> Result<Vec<OsString>> {
    ensure!(
        !s.stage.is_empty()
            && s.stage.len() <= 120
            && !s.stage.starts_with('-')
            && !s.stage.contains(['\r', '\n']),
        "请输入关卡编号或 stageId。"
    );
    ensure!(s.roster.is_file(), "请选择存档或名单 JSON。");
    ensure!(
        s.levels.is_file() || s.levels.is_dir(),
        "请选择 LevelData 文件或目录。"
    );
    ensure!(
        s.worker.join("worker.exe").is_file(),
        "请选择已准备好的独立原生 Worker。"
    );
    let m = read_json(&s.worker.join("stage-manifest.json"), 16 * 1024 * 1024)?;
    let worker_assets = m["localResources"]["streamingVersionId"]
        .as_str()
        .unwrap_or("未知");
    ensure!(
        worker_assets == r.assets,
        "Worker 资源版本 {worker_assets} 与所选发布 {} 不一致。",
        r.assets
    );
    ensure!(
        s.scratch.is_dir()
            && s.scratch.parent().is_some()
            && !s.scratch.starts_with(s.worker)
            && !s.worker.starts_with(s.scratch),
        "请选择独立的非 C 盘临时目录。"
    );
    ensure!(
        (1..=24).contains(&s.budget) && matches!(s.goal, "clear" | "perfect"),
        "无效的候选预算或目标。"
    );
    let budget = s.budget.to_string();
    let seed = s.seed.to_string();
    // Rust canonicalizes Windows paths as verbatim paths. The original Worker checks
    // manifest paths against ordinary drive paths; pass those only after validating
    // each path with local() above.
    let mut args = Vec::new();
    for (name, value) in [
        ("--stage", s.stage.to_owned()),
        ("--roster", crate::path_text(s.roster)),
        ("--levels", crate::path_text(s.levels)),
        ("--verify-with", crate::path_text(s.worker)),
        ("--package", crate::path_text(&r.package)),
        ("--goal", s.goal.to_owned()),
        ("--seed", seed),
        ("--max-evaluations", budget.clone()),
        ("--native-candidates", budget),
    ] {
        args.push(name.into());
        args.push(value.into());
    }
    Ok(args)
}

pub fn scratch_environment(cmd: &mut Command, dir: &Path) {
    for name in ["TEMP", "TMP", "TMPDIR", "DTNEXT_WORKER_SCRATCH"] {
        cmd.env(name, crate::path_text(dir));
    }
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONUTF8", "1");
}

pub(crate) fn desktop_script(repo: &Path, script: &str) -> Result<Command> {
    let mut cmd = command(Path::new("pwsh.exe"), repo);
    cmd.args(["-NoLogo", "-NoProfile", "-File"])
        .arg(crate::path_text(&repo.join("scripts").join(script)));
    let scratch = subdirs(repo, &["tmp", "gpui-build"])?;
    scratch_environment(&mut cmd, &scratch);
    Ok(cmd)
}

pub(crate) fn tool_binary(repo: &Path, tool: &str) -> Result<PathBuf> {
    let (group, name, fallback, required): (&str, &str, &str, &[&str]) = match tool {
        "server" => (
            "server",
            "dtnext.exe",
            "target/debug/dtnext.exe",
            &["dtnext.exe", "data-package.exe"],
        ),
        "data-package" => (
            "server",
            "data-package.exe",
            "target/debug/data-package.exe",
            &["dtnext.exe", "data-package.exe"],
        ),
        "base-plan" => (
            "base-plan",
            "dtnext-base-plan.exe",
            "target/debug/dtnext-base-plan.exe",
            &["dtnext-base-plan.exe"],
        ),
        "battle-solver" => (
            "battle-solver",
            "battle-solver.exe",
            "target/release/battle-solver.exe",
            &["battle-solver.exe"],
        ),
        _ => anyhow::bail!("无法识别工具类型"),
    };
    let root = repo.join("run/native-gpui/tool-versions");
    let pointer = root.join("active").join(format!("{group}.json"));
    match pointer.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(repo.join(fallback)),
        Err(e) => return Err(e.into()),
        Ok(meta) => ensure!(meta.file_type().is_file(), "构建选择记录不是普通文件"),
    }
    let root = root.canonicalize()?;
    let active = pointer.canonicalize()?;
    ensure!(
        root.starts_with(repo) && active.starts_with(&root),
        "构建选择记录不属于此仓库"
    );
    let choice = read_json(&active, 16 * 1024)?;
    let id = choice["buildId"]
        .as_str()
        .filter(|id| hex64(id))
        .context("构建指纹无效")?;
    ensure!(
        choice["schema"] == 1 && choice["component"] == group,
        "构建选择记录与组件不匹配"
    );
    let expected = root.join("archives").join(group).join(id);
    let directory = expected.canonicalize()?;
    ensure!(directory == expected, "归档目录指向了其他位置");
    let manifest = directory.join("manifest.json").canonicalize()?;
    ensure!(
        manifest == directory.join("manifest.json"),
        "归档清单指向了其他位置"
    );
    let manifest = read_json(&manifest, 64 * 1024)?;
    ensure!(
        manifest["schema"] == 1 && manifest["component"] == group && manifest["buildId"] == id,
        "归档清单与所选构建不匹配"
    );
    let files = manifest["files"].as_array().context("归档缺少文件清单")?;
    ensure!(
        files.len() == required.len(),
        "服务器及配套工具不是完整的一组"
    );
    let mut key = format!("schema=1\ncomponent={group}\n");
    for file in required {
        let mut matches = files.iter().filter(|entry| entry["name"] == *file);
        let item = matches.next().context("归档缺少组件文件")?;
        ensure!(matches.next().is_none(), "归档组件重复");
        let component_id = match *file {
            "dtnext.exe" => "server",
            "data-package.exe" => "data-package",
            "dtnext-base-plan.exe" => "base-plan",
            _ => "battle-solver",
        };
        ensure!(item["id"] == component_id, "归档组件标识不匹配");
        let artifact = directory.join(file).canonicalize()?;
        ensure!(artifact == directory.join(file), "归档组件指向了其他位置");
        let meta = artifact.metadata()?;
        ensure!(
            meta.is_file() && item["size"].as_u64() == Some(meta.len()),
            "归档组件大小已变更"
        );
        let mut input = fs::File::open(artifact)?;
        let mut digest = Sha256::new();
        std::io::copy(&mut input, &mut digest)?;
        let actual = format!("{:x}", digest.finalize());
        ensure!(
            item["sha256"].as_str() == Some(actual.as_str()),
            "归档组件摘要不匹配"
        );
        key.push_str(&format!("{component_id}={actual}\n"));
    }
    ensure!(
        format!("{:x}", Sha256::digest(key)) == id,
        "归档内容与所选版本指纹不符"
    );
    Ok(directory.join(name))
}

pub(crate) fn tool_command(repo: &Path, tool: &str, scratch: &[&str]) -> Result<Command> {
    let exe = tool_binary(repo, tool)?;
    ensure!(
        exe.is_file(),
        "缺少 {}，请先在「项目维护」构建对应工具。",
        exe.display()
    );
    let mut cmd = command(&exe, repo);
    scratch_environment(&mut cmd, &subdirs(repo, scratch)?);
    Ok(cmd)
}
