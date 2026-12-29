//! 桌面升级只替换发行清单中的程序文件。配置、资源和玩家数据始终留在原目录。
use super::{Args, atomic, os, os::no_links};
use crate::{
    backend::{self, hex64, read_json, read_limit},
    tool_catalog::{
        DESKTOP_INVENTORY_FIELD, DESKTOP_INVENTORY_VERSION, DESKTOP_VENDOR_DIR, DesktopBundle,
        RELEASE_CHECKSUMS as SUMS, RELEASE_MANIFEST as MANIFEST,
    },
    window::{error_text, tr},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Seek},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

fn gui_path() -> &'static str {
    crate::tool_catalog::required("gui").windows_path()
}

const MIB: u64 = 1024 * 1024;
const LEGACY_SERVICE_CONFIG: &str = "config/dtnext.toml";
const LEGACY_CONFIG_FILES: [&str; 2] = [LEGACY_SERVICE_CONFIG, "config/resources.toml"];
const ADDITIONAL_NOTICES: [&str; 2] = ["NOTICE", "tools/apk-build/LICENSE"];

#[derive(Serialize, Deserialize)]
struct Slot {
    id: Uuid,
    inventory: String,
}

#[derive(Serialize, Deserialize)]
struct Plan {
    next: Slot,
    backup: Slot,
    platform: String,
}

struct Bundle {
    info: Value,
    inventory: String,
    files: BTreeMap<String, String>,
}

fn path(root: &Path, name: &str) -> Result<PathBuf> {
    let dest = root.join(name);
    no_links(&dest)?;
    Ok(dest)
}

fn digest(mut file: File) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn identity(info: &Value, platform: &str) -> Result<()> {
    let rows = info["components"].as_array().context("缺少桌面组件")?;
    let bundle = DesktopBundle::parse(platform)?;
    let release = info["release"].as_str().context("缺少发行版本")?;
    let commit = info["commit"].as_str().context("缺少源码版本")?;
    ensure!(
        info["schema"] == 1
            && info["dirty"] == false
            && info["platform"] == platform
            && regex::Regex::new(r"^[a-f0-9]{40}$")?.is_match(commit)
            && (regex::Regex::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$")?.is_match(release)
                || release == format!("git-{}", &commit[..12]))
            && rows.len() == bundle.entries().count(),
        "版本、平台或组件数量不符"
    );
    for (id, file) in bundle.entries() {
        ensure!(
            rows.iter().any(|r| r["id"] == id
                && r["file"] == file
                && r["commit"] == commit
                && r["release"] == release
                && r["dirty"] == false
                && r["sha256"].as_str().is_some_and(hex64)),
            tr_format!("缺少配套组件或版本不符：{id}", "Missing or incompatible component: {id}")
        );
    }
    Ok(())
}

fn current_inventory(info: &Value) -> bool {
    info[DESKTOP_INVENTORY_FIELD].as_u64() == Some(DESKTOP_INVENTORY_VERSION)
}

fn manifest_files(
    platform: &str,
    info: &Value,
    installed: Option<&BTreeMap<&str, &str>>,
) -> Result<BTreeSet<String>> {
    let mut required = DesktopBundle::parse(platform)?.files().collect::<BTreeSet<_>>();
    if !current_inventory(info) {
        // Only already-installed programs and rollback slots can use an unversioned inventory.
        // Before and after the license transition it enumerated both local config paths.
        let installed = installed
            .filter(|_| info.get(DESKTOP_INVENTORY_FIELD).is_none())
            .context("不支持的桌面文件清单版本，请使用新版完整安装包")?;
        required.extend(LEGACY_CONFIG_FILES.map(str::to_owned));
        if ADDITIONAL_NOTICES.iter().all(|name| !installed.contains_key(name)) {
            for name in ADDITIONAL_NOTICES {
                required.remove(name);
            }
        }
    }
    Ok(required)
}

fn bundle(root: &Path, platform: &str, expected: Option<&str>, fresh: bool) -> Result<Bundle> {
    let bytes = read_limit(&path(root, SUMS)?, 8 * MIB)?;
    let inventory = format!("{:x}", Sha256::digest(&bytes));
    ensure!(
        expected.is_none_or(|v| v == inventory),
        "待切换版本的校验单已变化"
    );
    let info = read_json(&path(root, MANIFEST)?, MIB)?;
    identity(&info, platform)?;
    let mut checksums = BTreeMap::new();
    for line in std::str::from_utf8(&bytes)?.lines() {
        let (hash, name) = line.split_once("  ").context("校验单格式错误")?;
        ensure!(
            hex64(hash) && checksums.insert(name, hash).is_none(),
            tr_format!("重复或无效的包文件：{name}", "Duplicate or invalid package file: {name}")
        );
    }
    let mut required = manifest_files(platform, &info, (!fresh).then_some(&checksums))?;
    required.remove(SUMS);
    let mut files = BTreeMap::new();
    for (name, hash) in checksums {
        ensure!(
            required.remove(name),
            tr_format!("无效的包文件：{name}", "Invalid package file: {name}")
        );
        if LEGACY_CONFIG_FILES.contains(&name) {
            // The old publisher listed these, but installed settings are local and never backed up.
            continue;
        }
        let file = File::open(path(root, name)?)
            .with_context(|| tr_format!("缺少文件 {name}", "Missing file: {name}"))?;
        ensure!(
            digest(file)? == hash,
            tr_format!("文件校验失败：{name}", "File verification failed: {name}")
        );
        files.insert(name.to_owned(), hash.to_owned());
    }
    ensure!(required.is_empty(), "包内校验单不完整");
    files.insert(SUMS.into(), inventory.clone());
    for row in info["components"].as_array().unwrap() {
        let name = row["file"].as_str().unwrap();
        ensure!(
            row["sha256"] == files[name],
            tr_format!("组件校验和不匹配：{name}", "Component checksum mismatch: {name}")
        );
    }
    // 额外的 DLL 等本机改动不得跟随新程序一起生效。
    let mut stack = vec![root.join("target"), root.join(DESKTOP_VENDOR_DIR)];
    if platform == "windows-x64-desktop" {
        stack.push(root.join("tools/il2cpp/bridge/loader/dist"));
    }
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let item = entry?.path();
            no_links(&item)?;
            if item.is_dir() {
                stack.push(item);
            } else {
                let rel = item
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                ensure!(
                    files.contains_key(&rel),
                    tr_format!(
                        "请先另存额外程序文件：{rel}",
                        "Move this extra program file elsewhere first: {rel}"
                    )
                );
            }
        }
    }
    Ok(Bundle {
        info,
        inventory,
        files,
    })
}

fn archive(
    input: &Path,
    platform: &str,
    expected: Option<&str>,
    dest: Option<&Path>,
) -> Result<(Value, String)> {
    ensure!(
        backend::safe_path(input)
            && input
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("zip"))
            && input
                .components()
                .skip(1)
                .all(|s| !s.as_os_str().to_string_lossy().contains(':')),
        "请选本机桌面 ZIP"
    );
    no_links(input)?;
    let name = input
        .file_name()
        .and_then(|v| v.to_str())
        .context("无效的 ZIP 名称")?;
    let mut published = BTreeSet::new();
    for list in [
        input.with_file_name(format!("{name}.sha256")),
        input.with_file_name(SUMS),
    ] {
        no_links(&list)?;
        if !list.try_exists()? {
            continue;
        }
        for line in std::str::from_utf8(&read_limit(&list, MIB)?)?.lines() {
            if let Some((hash, file)) = line.split_once("  ") {
                if file == name {
                    published.insert(hash.to_ascii_lowercase());
                }
            }
        }
    }
    ensure!(
        published.len() == 1,
        "请将同一发行页的 SHA256SUMS.txt 放在 ZIP 旁并保留原文件名"
    );
    let mut file = File::options().read(true).share_mode(1).open(input)?;
    ensure!(file.metadata()?.len() <= 2048 * MIB, "压缩包过大");
    let hash = digest(file.try_clone()?)?;
    ensure!(
        published.contains(&hash) && expected.is_none_or(|v| v == hash),
        "压缩包与校验单或预览不符"
    );
    file.rewind()?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut required = DesktopBundle::parse(platform)?.files().collect::<BTreeSet<_>>();
    ensure!(zip.len() == required.len(), "桌面包文件数量不符");
    let mut total = 0;
    let mut manifest = Value::Null;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name().to_owned();
        ensure!(
            required.remove(&name) && f.is_file() && f.size() <= 1024 * MIB,
            tr_format!("不允许的包文件：{name}", "Package file not allowed: {name}")
        );
        total += f.size();
        ensure!(total <= 4096 * MIB, "解压体积过大");
        if name == MANIFEST {
            let mut bytes = Vec::new();
            (&mut f).take(MIB + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= MIB, "清单过大");
            manifest = serde_json::from_slice(&bytes)?;
            identity(&manifest, platform)?;
            ensure!(current_inventory(&manifest), "需要新版桌面文件清单");
            if let Some(root) = dest {
                atomic(&path(root, &name)?, &bytes)?;
            }
        } else if let Some(root) = dest {
            let to = path(root, &name)?;
            fs::create_dir_all(to.parent().unwrap())?;
            let size = f.size();
            let mut out = File::create_new(to)?;
            ensure!(
                io::copy(&mut f.take(size + 1), &mut out)? == size,
                "文件长度不符"
            );
            out.sync_all()?;
        }
    }
    Ok((manifest, hash))
}

fn copy_verified(from: &Path, to: &Path, hash: &str) -> Result<()> {
    let dir = to.parent().context("缺少上级目录")?;
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut File::open(from)?, &mut temp)?;
    temp.as_file().sync_all()?;
    ensure!(
        digest(File::open(temp.path())?)? == hash,
        "文件复制校验失败"
    );
    temp.persist(to).map_err(|e| e.error)?;
    Ok(())
}

fn install(from: &Path, to: &Path, b: &Bundle) -> Result<()> {
    for (name, hash) in &b.files {
        copy_verified(&path(from, name)?, &path(to, name)?, hash)
            .with_context(|| tr_format!("无法替换 {name}", "Could not replace {name}"))?;
    }
    bundle(
        to,
        b.info["platform"].as_str().unwrap(),
        Some(&b.inventory),
        false,
    )?;
    Ok(())
}

fn require_compatible_settings(root: &Path, info: &Value) -> Result<()> {
    if !current_inventory(info) {
        ensure!(
            path(root, LEGACY_SERVICE_CONFIG)?.is_file(),
            tr_format!(
                "旧版桌面需要原有服务配置，未切换版本：{LEGACY_SERVICE_CONFIG}",
                "The previous launcher requires the original server configuration. The version was not changed: {LEGACY_SERVICE_CONFIG}"
            )
        );
    }
    Ok(())
}

fn check_notice_replacement(root: &Path, current: &Bundle, next: &Bundle) -> Result<()> {
    for name in ADDITIONAL_NOTICES {
        if next.files.contains_key(name) && !current.files.contains_key(name) {
            ensure!(
                !path(root, name)?.try_exists()?,
                tr_format!("请先另存本地文件：{name}", "Move this local file elsewhere first: {name}")
            );
        }
    }
    Ok(())
}

fn retire_notices(root: &Path, previous: &Bundle, next: &Bundle) -> Result<()> {
    for name in ADDITIONAL_NOTICES {
        if let Some(hash) = previous.files.get(name)
            && !next.files.contains_key(name)
        {
            let file = path(root, name)?;
            if file.is_file() && &digest(File::open(&file)?)? == hash {
                fs::remove_file(file)?;
            }
        }
    }
    Ok(())
}

fn slot(vault: &Path, id: Uuid) -> Result<PathBuf> {
    path(vault, &format!("slots/{id}"))
}

fn save(file: &Path, data: &impl Serialize) -> Result<()> {
    atomic(file, &serde_json::to_vec(data)?)
}

fn remove(file: &Path) -> Result<()> {
    if file.try_exists()? {
        fs::remove_file(file)?;
    }
    Ok(())
}

type Handle = *mut std::ffi::c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Handle, isize) -> i32, param: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
}

fn message(text: &str) {
    crate::show_startup_dialog("DoctorateNext", text, 0);
}

fn start(root: &Path) -> Result<bool> {
    unsafe extern "system" fn window(hwnd: Handle, data: isize) -> i32 {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            let target = &mut *(data as *mut u32);
            if *target == owner && IsWindowVisible(hwnd) != 0 {
                *target = 0;
                return 0;
            }
        }
        1
    }
    let mut app = backend::command(&path(root, gui_path())?, root).spawn()?;
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        ensure!(app.try_wait()?.is_none(), "新版桌面在打开窗口前退出");
        let mut pid = app.id();
        unsafe {
            EnumWindows(window, (&mut pid as *mut u32) as isize);
        }
        if pid == 0 {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(false)
}

fn apply(root: &Path, vault: &Path, launcher: u32) -> Result<()> {
    if let Ok(process) = os::Process::open(launcher) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while process.running() {
            ensure!(Instant::now() < deadline, "启动器仍在运行");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    ensure!(
        [
            crate::tool_catalog::required("server").bin(),
            crate::tool_catalog::required("gui").bin(),
            "Arknights",
        ]
        .iter()
        .all(|n| os::processes(n).is_empty()),
        "请正常退出游戏、服务端和其他桌面窗口后再打开。"
    );
    let pending = path(vault, "pending.json")?;
    let journal = path(vault, "switching.json")?;
    let previous = path(vault, "previous.json")?;
    let restore = || -> Result<()> {
        let plan: Plan = serde_json::from_value(read_json(&journal, MIB)?)?;
        let backup = slot(vault, plan.backup.id)?;
        let old = bundle(&backup, &plan.platform, Some(&plan.backup.inventory), false)?;
        install(&backup, root, &old)?;
        if ADDITIONAL_NOTICES.iter().any(|name| !old.files.contains_key(*name))
            && let Ok(next) = bundle(
                &slot(vault, plan.next.id)?,
                &plan.platform,
                Some(&plan.next.inventory),
                false,
            )
        {
            retire_notices(root, &next, &old)?;
        }
        remove(&pending)?;
        remove(&journal)
    };
    if journal.try_exists()? {
        restore()?;
        message(tr("上次升级中断，已核验并恢复原程序。请重新打开。"));
        return Ok(());
    }
    let plan: Plan = serde_json::from_value(read_json(&pending, MIB)?)?;
    let switch = || -> Result<bool> {
        let next = slot(vault, plan.next.id)?;
        let backup = slot(vault, plan.backup.id)?;
        let current = bundle(root, &plan.platform, Some(&plan.backup.inventory), false)?;
        let candidate = bundle(&next, &plan.platform, Some(&plan.next.inventory), false)?;
        require_compatible_settings(root, &candidate.info)?;
        check_notice_replacement(root, &current, &candidate)?;
        fs::create_dir(&backup)?;
        install(root, &backup, &current)?;
        // 完整备份核验通过后才允许触碰安装目录。恢复过程也可以中断后重试。
        save(&journal, &plan)?;
        install(&next, root, &candidate)?;
        retire_notices(root, &current, &candidate)?;
        start(root)
    };
    match switch() {
        Err(e) => {
            if journal.try_exists()? {
                restore()?;
            } else {
                remove(&pending)?;
            }
            bail!(tr_format!(
                "切换未完成，已保留原版本。{}",
                "The update failed. The previous version was kept. {}",
                error_text(&e)
            ))
        }
        Ok(visible) => {
            save(&previous, &plan.backup)?;
            remove(&pending)?;
            remove(&journal)?;
            if !visible {
                message(tr(
                    "新版仍在运行，尚未确认窗口。若无法显示，正常退出后按住 Shift 双击原入口退回。",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn run(tokens: impl Iterator<Item = String>) -> Result<Value> {
    // 中断恢复时清单可能正在替换，隔离进程只按自身固定位置定位。
    let exe = std::env::current_exe()?;
    let worker = exe.ends_with(".desktop-update/worker.exe");
    let result = (|| {
        let root = if worker {
            exe.ancestors()
                .nth(2)
                .context("无法定位安装目录")?
                .to_owned()
        } else {
            crate::find_repo()?
        };
        crate::window::load_locale(&root);
        let args = Args::parse(root, tokens)?;
        let root = args.repo();
        ensure!(
            backend::safe_path(root)
                && !root.join(".git").try_exists()?
                && root.join(crate::tool_catalog::LAUNCHER).is_file(),
            "升级仅适用于解压的本机桌面包"
        );
        let vault = path(root, ".desktop-update")?;
        fs::create_dir_all(&vault)?;
        let _lease = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .share_mode(0)
            .open(path(&vault, "lock")?)
            .context("另一项升级操作仍在进行")?;
        let action = args.req("Action")?;
        if worker {
            ensure!(action == "apply", "无效的升级操作");
            apply(root, &vault, args.req("LauncherPid")?.parse()?)?;
            return Ok(Value::Null);
        }
        prepare(&args, &vault, action)
    })();
    if worker && let Err(e) = &result {
        message(&tr_format!(
            "桌面切换失败，请保留原目录。\n{}",
            "Could not switch launcher versions. Keep the original folder.\n{}",
            error_text(e)
        ));
    }
    result
}

fn prepare(args: &Args, vault: &Path, action: &str) -> Result<Value> {
    let root = args.repo();
    ensure!(
        !path(vault, "switching.json")?.try_exists()?,
        "请从原入口重新打开以恢复中断的升级"
    );
    let pending = path(vault, "pending.json")?;
    if action == "cancel" {
        remove(&pending)?;
        return Ok(json!({"state":"cancelled","message":"已取消，下次仍使用当前版本。"}));
    }
    ensure!(!pending.try_exists()?, "已有待切换版本，请先取消");
    let meta = read_json(&path(root, MANIFEST)?, MIB)?;
    let platform = meta["platform"].as_str().context("缺少平台信息")?;
    let current = bundle(root, platform, None, false)?;
    let queue = matches!(action, "queue" | "rollback" | "recover");
    let expected = if matches!(action, "queue" | "rollback") {
        Some(args.req("ExpectedSha")?)
    } else {
        None
    };
    let rollback = matches!(action, "previous" | "rollback" | "recover");
    let (next, candidate, fingerprint) = if rollback {
        let previous: Slot =
            serde_json::from_value(read_json(&path(vault, "previous.json")?, MIB)?)?;
        let b = bundle(
            &slot(vault, previous.id)?,
            platform,
            Some(&previous.inventory),
            false,
        )?;
        ensure!(
            expected.is_none_or(|s| s == b.inventory),
            "旧版已变化，请重新核对"
        );
        require_compatible_settings(root, &b.info)?;
        (previous, b.info, b.inventory)
    } else {
        ensure!(matches!(action, "preview" | "queue"), "无效的升级操作");
        let id = Uuid::new_v4();
        let dir = slot(vault, id)?;
        let temp = if queue {
            Some(tempfile::tempdir_in(vault)?)
        } else {
            None
        };
        let (info, hash) = archive(
            Path::new(args.req("Archive")?),
            platform,
            expected,
            temp.as_ref().map(|d| d.path()),
        )?;
        ensure!(
            info["commit"] != current.info["commit"] || info["release"] != current.info["release"],
            "已是当前版本，无需升级"
        );
        let mut inventory = String::new();
        if let Some(temp) = temp {
            inventory = bundle(temp.path(), platform, None, true)?.inventory;
            fs::create_dir_all(dir.parent().unwrap())?;
            fs::rename(temp.path(), dir)?;
        }
        (Slot { id, inventory }, info, hash)
    };
    if queue {
        copy_verified(
            &path(root, gui_path())?,
            &path(vault, "worker.exe")?,
            &current.files[gui_path()],
        )?;
        save(
            &pending,
            &Plan {
                next,
                backup: Slot {
                    id: Uuid::new_v4(),
                    inventory: current.inventory,
                },
                platform: platform.into(),
            },
        )?;
    }
    Ok(json!({
        "state":if queue {"queued"} else {"preview"}, "rollback":rollback,
        "oldVersion":current.info["release"],"newVersion":candidate["release"],
        "commit":candidate["commit"], "sha256":fingerprint,
        "message":if queue {"完整校验通过。退出桌面后双击原入口切换，存档和配置不移动。"} else {"请核对程序版本和指纹。"}
    }))
}
