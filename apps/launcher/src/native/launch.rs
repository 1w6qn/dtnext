use super::{Args, atomic, client, installed_resource, os, with_plugin_lock};
use crate::{backend, path_text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

mod game_process {
    use anyhow::{Context, Result, anyhow, ensure};
    use std::{
        io,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::Path,
        process::{Child, Command},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_ELEVATION_REQUIRED, WAIT_OBJECT_0},
        System::{
            Com::{
                COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
            },
            Threading::{GetProcessId, INFINITE, WaitForSingleObject},
        },
        UI::Shell::{
            SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        },
    };

    pub(in crate::native) enum GameProcess {
        Direct(Child),
        Elevated { handle: OwnedHandle, pid: u32 },
    }

    impl GameProcess {
        pub(in crate::native) fn id(&self) -> u32 {
            match self {
                Self::Direct(child) => child.id(),
                Self::Elevated { pid, .. } => *pid,
            }
        }

        pub(in crate::native) fn wait(&mut self) -> io::Result<()> {
            match self {
                Self::Direct(child) => child.wait().map(|_| ()),
                Self::Elevated { handle, .. } => {
                    if unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) }
                        == WAIT_OBJECT_0
                    {
                        Ok(())
                    } else {
                        Err(io::Error::last_os_error())
                    }
                }
            }
        }
    }

    fn needs_elevation(error: &io::Error) -> bool {
        error.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED as i32)
    }

    pub(in crate::native) fn launch(game: &Path, mut direct: Command) -> Result<GameProcess> {
        match direct.spawn() {
            Ok(child) => Ok(GameProcess::Direct(child)),
            Err(error) if needs_elevation(&error) => {
                // ShellExecuteExW cannot apply Command's environment filtering. Do not
                // silently start with inherited overrides or a different connection.
                ensure!(
                    ["DTNEXT_REMOTE_SERVER_ORIGIN_V1", "DTNEXT_PLUGIN_CONFIG"]
                        .iter()
                        .all(|name| std::env::var_os(name).is_none()),
                    "游戏需要管理员权限，但当前存在客户端连接环境变量；请清除覆盖变量后再启动。"
                );
                elevated(game)
            }
            Err(error) => Err(error.into()),
        }
    }

    struct ComApartment;
    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }

    fn elevated(game: &Path) -> Result<GameProcess> {
        let exe = game.join("Arknights.exe");
        ensure!(
            exe.is_absolute() && exe.is_file(),
            "找不到预期的 Arknights.exe。"
        );
        let file: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let dir: Vec<u16> = game.as_os_str().encode_wide().chain([0]).collect();
        let verb: Vec<u16> = "runas".encode_utf16().chain([0]).collect();
        let hr = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        ensure!(
            hr >= 0,
            "无法初始化 Windows 游戏启动服务（0x{:08X}）。",
            hr as u32
        );
        let _apartment = ComApartment;

        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpDirectory: dir.as_ptr(),
            nShow: 1, // SW_SHOWNORMAL
            ..Default::default()
        };
        eprintln!("DTNEXT-PHASE 游戏需要管理员权限，请在 Windows 提示中确认…");
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                return Err(anyhow!("已取消 Windows 权限确认，未启动游戏。"));
            }
            return Err(error).context("Windows 未能以管理员权限启动游戏");
        }
        ensure!(!info.hProcess.is_null(), "Windows 未返回游戏进程句柄。");
        let handle = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        let pid = unsafe { GetProcessId(handle.as_raw_handle()) };
        ensure!(pid != 0, "Windows 未返回游戏进程编号。");
        Ok(GameProcess::Elevated { handle, pid })
    }
}
use game_process::GameProcess;

pub(super) const VERSION: &str = "/config/prod/official/Windows/version";

pub(super) fn http(seconds: u64) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .https_only(false)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(seconds))
        .build()?)
}

pub(super) fn response(request: reqwest::blocking::RequestBuilder, limit: u64) -> Result<Value> {
    let reply = request.send()?;
    ensure!(
        reply.status() == reqwest::StatusCode::OK,
        "版本或状态请求失败，HTTP {}",
        reply.status()
    );
    let mut data = Vec::new();
    reply.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "响应超过大小限制");
    Ok(dtnext_json::from_slice(&data)?)
}

fn closed(repo: &Path) -> Result<()> {
    ensure!(os::processes("Arknights").is_empty(), "请先正常退出游戏。");
    let update = repo.join("tools/il2cpp/bridge/loader/dist/hgsdk-delivery.json");
    if update.try_exists()? {
        let doc = backend::read_json(&update, 1024 * 1024)?;
        ensure!(
            matches!(doc["status"].as_str(), Some("installed" | "superseded")),
            "上次客户端更新尚未结束。"
        );
    }
    Ok(())
}

pub(super) fn supported(game: &Path, marker: &[u8], max: u64) -> Result<()> {
    let mut file = fs::File::open(game.join("il2cpp_bridge.dll"))?;
    ensure!(file.metadata()?.len() <= max, "客户端桥文件过大。");
    let mut buf = vec![0u8; 131072];
    let mut previous = 0;
    loop {
        let n = file.read(&mut buf[previous..])?;
        if n == 0 {
            bail!("当前客户端桥不支持该模式，请先更新客户端桥。");
        }
        let end = n + previous;
        if buf[..end].windows(marker.len()).any(|w| w == marker) {
            return Ok(());
        }
        previous = end.min(marker.len() - 1);
        buf.copy_within(end - previous..end, 0);
    }
}

fn game_command(game: &Path) -> Command {
    let mut cmd = Command::new(game.join("Arknights.exe"));
    cmd.current_dir(game)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("DTNEXT_REMOTE_SERVER_ORIGIN_V1");
    cmd
}

fn checked_origin(input: &str) -> Result<String> {
    let error = "请输入第三方服 HTTPS 域名，可带端口，不要带路径、账号或密钥";
    let authority = input.trim().strip_prefix("https://").context(error)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            ensure!(
                !port.starts_with('0') && port.bytes().all(|b| b.is_ascii_digit()),
                "{error}"
            );
            (
                host,
                Some(
                    port.parse::<u16>()
                        .ok()
                        .filter(|p| *p != 0)
                        .context(error)?,
                ),
            )
        }
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    ensure!(
        host.len() <= 253
            && host.contains('.')
            && host.bytes().any(|b| b.is_ascii_alphabetic())
            && host.split('.').all(|part| !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
        "{error}"
    );
    ensure!(
        !["hypergryph.com", "hycdn.cn", "localhost"]
            .into_iter()
            .any(|domain| host == domain
                || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))),
        "官服请用内置配置，第三方服不接受官服域名或 localhost"
    );
    let origin = match port {
        Some(p) if p != 443 => format!("https://{host}:{p}"),
        _ => format!("https://{host}"),
    };
    ensure!(
        reqwest::Url::parse(&origin)?.domain() == Some(host.as_str()),
        "{error}"
    );
    Ok(origin)
}

fn remote(args: &Args, game: &Path) -> Result<Value> {
    let origin = checked_origin(args.req("Origin")?)?;
    supported(game, b"DTNEXT_REMOTE_SERVER_ORIGIN_V1", 512 << 20)?;
    closed(args.repo())?;
    let pc = client::version(game)?;
    eprintln!("DTNEXT-PHASE 正在检查第三方服的 HTTPS 和 Windows 版本…");
    let version = response(http(8)?.get(format!("{origin}{VERSION}")), 8192)
        .context("第三方服需有效 HTTPS 证书及 Windows 版本接口，不能重定向。")?;
    ensure!(
        version["clientVersion"] == pc
            && version["resVersion"]
                .as_str()
                .is_some_and(|s| s.len() <= 80 && crate::history_key(s)),
        "第三方服未返回匹配 PC {pc} 的版本。"
    );
    let mut result = json!({"kind":"third-party-preflight","endpoint":origin,"clientVersion":pc,"resourceVersion":version["resVersion"]});
    if args.flag("CheckOnly") {
        return Ok(result);
    }
    closed(args.repo())?;
    let dir = backend::subdirs(args.repo(), &["run", "native-gpui", "remote-client"])?;
    ensure!(
        os::plain(&dir) && dir == args.repo().join("run/native-gpui/remote-client"),
        "第三方配置目录不能经过链接。"
    );
    let config = dir.join("plugin-config.json");
    atomic(
        &config,
        br#"{"version":1,"plugins":{"local-service":{"enabled":true,"historyResources":false}}}"#,
    )?;
    eprintln!("DTNEXT-PHASE 正在启动第三方服会话…");
    let child = game_command(game)
        .env("DTNEXT_PLUGIN_CONFIG", path_text(&config))
        .env("DTNEXT_REMOTE_SERVER_ORIGIN_V1", origin)
        .spawn()?;
    result["kind"] = json!("third-party-launch");
    result["pid"] = json!(child.id());
    Ok(result)
}

struct Change {
    file: PathBuf,
    before: Option<String>,
    after: Option<String>,
    backup: Option<PathBuf>,
    changed: bool,
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn read_config(file: &Path) -> Result<Option<Vec<u8>>> {
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            ensure!(
                meta.is_file() && os::plain(file),
                "插件配置必须为本机普通文件。"
            );
            Ok(Some(backend::read_limit(file, 16 << 20)?))
        }
    }
}
impl Change {
    fn apply(file: PathBuf, work: &Path, port: Option<u16>, history: bool) -> Result<Self> {
        let bytes = read_config(&file)?;
        let before = bytes.as_deref().map(digest);
        let mut doc: Value = match bytes.as_deref() {
            None => json!({"version":1,"plugins":{}}),
            Some(data) => {
                dtnext_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
                    .context("现有插件配置无法解析，原文件保留。")?
            }
        };
        ensure!(
            doc["version"] == 1 && doc["plugins"].is_object(),
            "现有插件配置结构不兼容。"
        );
        let plugins = doc["plugins"].as_object_mut().unwrap();
        let mut change = Self {
            file,
            before: before.clone(),
            after: before.clone(),
            backup: None,
            changed: false,
        };
        if let Some(local) = plugins.get("local-service") {
            ensure!(local.is_object(), "本机连接配置无效。");
        }
        if let Some(port) = port {
            let local = plugins.entry("local-service").or_insert_with(|| json!({}));
            if local["enabled"] == true
                && local["port"] == port
                && (local["historyResources"] == true) == history
            {
                return Ok(change);
            }
            local["enabled"] = json!(true);
            local["port"] = json!(port);
            local["historyResources"] = json!(history);
        } else if let Some(local) = plugins
            .get_mut("local-service")
            .filter(|v| v.get("enabled").is_some() && v["enabled"] != false)
        {
            local["enabled"] = json!(false);
        } else {
            return Ok(change);
        }
        if let (Some(data), Some(hash)) = (&bytes, &before) {
            let root = backend::subdirs(work, &["backups"])?;
            let backup = root.join(format!("dtnext-plugins.{hash}.json"));
            if !backup.try_exists()? {
                atomic(&backup, data)?;
            }
            ensure!(
                read_config(&backup)?.as_ref() == Some(data),
                "原插件配置备份校验失败。"
            );
            change.backup = Some(backup);
        }
        let replacement = serde_json::to_vec_pretty(&doc)?;
        ensure!(
            read_config(&change.file)? == bytes,
            "插件配置已变化，请重新读取。"
        );
        atomic(&change.file, &replacement)?;
        change.changed = true;
        change.after = Some(digest(&replacement));
        Ok(change)
    }

    fn restore(&self) -> Result<()> {
        if !self.changed {
            return Ok(());
        }
        with_plugin_lock(&self.file, || {
            ensure!(
                read_config(&self.file)?.as_deref().map(digest) == self.after,
                "插件配置已被修改，保留最新内容，未覆盖。"
            );
            if let Some(backup) = &self.backup {
                let data = read_config(backup)?.context("缺少原始配置备份")?;
                ensure!(Some(digest(&data)) == self.before, "插件配置备份已变更。");
                atomic(&self.file, &data)
            } else {
                fs::remove_file(&self.file)?;
                Ok(())
            }
        })
    }
}

pub(super) struct Session {
    pub(super) game: Option<GameProcess>,
    change: Change,
}
impl Session {
    pub(super) fn restore(&self) -> Result<()> {
        self.change.restore()
    }
}

pub(super) fn switch(
    repo: &Path,
    game: &Path,
    work: &Path,
    port: Option<u16>,
    history: bool,
    configure: bool,
) -> Result<Session> {
    let file = game.join("dtnext-plugins.json");
    if let Some(custom) = std::env::var_os("DTNEXT_PLUGIN_CONFIG").filter(|s| !s.is_empty()) {
        ensure!(
            client::same_path(Path::new(&custom), &file),
            "DTNEXT_PLUGIN_CONFIG 指向其他文件，请先清除该环境变量。"
        );
    }
    ensure!(os::plain(work), "连接状态目录无效。");
    eprintln!("DTNEXT-PHASE 正在确认客户端配置…");
    let change = with_plugin_lock(&file, || {
        closed(repo)?;
        Change::apply(file.clone(), work, port, history)
    })?;
    let child = if configure {
        None
    } else {
        eprintln!("DTNEXT-PHASE 正在启动游戏客户端…");
        let result = closed(repo).and_then(|_| {
            ensure!(
                read_config(&file)?.as_deref().map(digest) == change.after,
                "连接配置已变化，未启动游戏。"
            );
            game_process::launch(game, game_command(game))
        });
        match result {
            Ok(process) => Some(process),
            Err(e) => {
                if os::processes("Arknights").is_empty() {
                    change.restore().context("启动失败，恢复原配置失败")?;
                }
                return Err(e);
            }
        }
    };
    let state = json!({
        "mode":if port.is_some(){"Private"}else{"Official"},
        "status":if configure{"configured"}else{"game-started-awaiting-client-verification"},
        "gameExe":path_text(&game.join("Arknights.exe")),"pluginConfigPath":path_text(&file),
        "configChanged":change.changed,"configBackup":change.backup.as_deref().map(path_text),
        "gamePid":child.as_ref().map(GameProcess::id),"originalPluginSha256":change.before,"pluginConfigSha256":change.after,
        "updatedAt":chrono::Utc::now().to_rfc3339()
    });
    if let Err(e) = atomic(
        &work.join("switch.state.json"),
        &serde_json::to_vec_pretty(&state)?,
    ) {
        if configure {
            change.restore()?;
            return Err(e);
        }
        eprintln!("游戏已启动，无法写入切换记录：{e}");
    }
    Ok(Session {
        game: child,
        change,
    })
}

const SERVICE_READY_LIMIT: Duration = Duration::from_secs(45);
const INITIAL_MATERIALIZATION_LIMIT: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq, Eq)]
enum ServiceStartupProgress {
    Waiting,
    Materializing,
    Expired,
}

fn service_startup_progress(initial: bool, elapsed: Duration) -> ServiceStartupProgress {
    if elapsed
        >= if initial {
            INITIAL_MATERIALIZATION_LIMIT
        } else {
            SERVICE_READY_LIMIT
        }
    {
        ServiceStartupProgress::Expired
    } else if elapsed >= SERVICE_READY_LIMIT {
        ServiceStartupProgress::Materializing
    } else {
        ServiceStartupProgress::Waiting
    }
}

fn local_service(args: &Args, game: &Path) -> Result<(PathBuf, u16, os::Process)> {
    let work = backend::local(args.req("ServiceWork")?)?;
    let pid = args.req("ServiceId")?.parse()?;
    let port: u16 = args.req("Port")?.parse()?;
    ensure!(
        port >= 1024 && work.starts_with(args.repo().join("run/native-gpui/service")),
        "需要当前桌面启动的本机服务。"
    );
    let pc = args.req("ClientVersion")?;
    ensure!(
        client::version(game)? == pc,
        "当前游戏版本不匹配所选发布 {pc}。"
    );
    let resource = args.req("ResourceVersion")?;
    let server = os::Process::server(args.repo(), pid)
        .context("本机服务已退出或身份已变化，请检查服务日志。")?;
    let started = Instant::now();
    let initial = args.flag("InitialMaterialization");
    let mut announced = false;
    let web = http(2)?;
    eprintln!("DTNEXT-PHASE 正在等待本机服务就绪并核对资源版本…");
    loop {
        if !server.running() {
            if let Some(log) = args
                .get("ServiceLog")
                .and_then(|p| backend::local(p).ok())
                .filter(|p| p.starts_with(args.repo().join("run")))
            {
                if incompatible(&log) {
                    bail!("当前存档格式不兼容，请换用其他存档或新建存档。");
                }
            }
            bail!("本机服务在就绪前已退出，请查看服务器详情中的日志。");
        }
        if os::listening(port, pid)
            && let Ok(doc) = response(web.get(format!("http://127.0.0.1:{port}{VERSION}")), 8192)
        {
            ensure!(
                doc["clientVersion"] == pc && doc["resVersion"] == resource,
                "本机服务返回的版本与所选发布不一致。"
            );
            break;
        }
        match service_startup_progress(initial, started.elapsed()) {
            ServiceStartupProgress::Expired if initial => {
                bail!("首次初始化存档等待超时（5分钟）。本机服务可能仍在运行，请查看服务器日志。")
            }
            ServiceStartupProgress::Expired => bail!("本机服务未就绪，请检查游戏端口 {port}。"),
            ServiceStartupProgress::Materializing if !announced => {
                eprintln!("DTNEXT-PHASE 正在首次初始化存档，进程仍在运行（最长等待5分钟）…");
                announced = true;
            }
            _ => {}
        }
        sleep(Duration::from_millis(250));
    }
    if args.flag("RequireInstalledResourceMatch") {
        ensure!(
            installed_resource(args.repo(), game)? == resource,
            "已安装资源与所选发布不匹配，请重新检测游戏安装。"
        );
    }
    ensure!(
        server.running() && os::listening(port, pid),
        "本窗口的服务已停止监听。"
    );
    Ok((work, port, server))
}

fn incompatible(log: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(log) else {
        return false;
    };
    let _ = file.seek(SeekFrom::End(-65536));
    let mut bytes = vec![];
    let _ = file.take(65536).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .take(16)
        .any(|s| s.contains("存档目录格式不兼容"))
}

pub(super) fn launch_remote(args: &Args) -> Result<Value> {
    let game = client::game(args)?;
    ensure!(
        client::bridge_status(args.repo(), &game) == client::BridgeStatus::Registered,
        "找不到装有已登记桥的游戏客户端。"
    );
    remote(args, &game)
}

pub(super) fn run(args: &Args) -> Result<Value> {
    use client::BridgeStatus;
    let game = client::game(args)?;
    let status = client::bridge_status(args.repo(), &game);
    let action = args.req("Action")?;
    let private = match action {
        "private" | "configure-private" => true,
        "official" | "configure-official" => false,
        _ => bail!("未知的启动方式"),
    };
    let configure = action.starts_with("configure-");
    ensure!(
        status == BridgeStatus::Registered || (!private && status == BridgeStatus::Clean),
        "客户端桥未安装或安装记录不匹配。"
    );
    let service = private.then(|| local_service(args, &game)).transpose()?;
    if args.flag("CheckOnly") {
        return Ok(
            json!({"action":action,"bridge":status,"version":client::version(&game)?,"checkOnly":true}),
        );
    }
    if status == BridgeStatus::Clean {
        closed(args.repo())?;
        return if configure {
            Ok(json!({"action":action,"changed":false}))
        } else {
            Ok(
                json!({"action":action,"gamePid":game_process::launch(&game, game_command(&game))?.id()}),
            )
        };
    }
    let (work, port) = match &service {
        Some((dir, port, _)) => (dir.clone(), Some(*port)),
        None => (
            backend::subdirs(args.repo(), &["run", "native-gpui", "client-switch"])?,
            None,
        ),
    };
    let session = switch(args.repo(), &game, &work, port, false, configure)?;
    Ok(
        json!({"action":action,"gamePid":session.game.as_ref().map(GameProcess::id),"gameLaunchRequested":!configure,"changed":session.change.changed}),
    )
}
