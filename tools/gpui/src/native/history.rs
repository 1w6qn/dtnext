use super::{Args, client, launch, manage, os};
use crate::{backend, history_key, path_text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::Write,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

fn troop(args: &Args) -> Result<Value> {
    let Some(root) = args.get("MainWorkDir") else {
        return manage::troop(args);
    };
    // 独立启动的开发服务使用自己的工作目录。只有原进程、启动时间和回环监听都匹配时才能发请求。
    let root = backend::local(root)?;
    let state = backend::read_json(&root.join("launch.state.json"), 1024 * 1024)?;
    let url = reqwest::Url::parse(state["manageUrl"].as_str().context("缺少本机服务地址")?)?;
    ensure!(
        state["authMode"] == "single"
            && url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "常规本机服务不可用。"
    );
    let port = url.port_or_known_default().context("缺少本机管理端口")?;
    let pid = u32::try_from(state["serverPid"].as_u64().context("缺少服务进程号")?)?;
    let process = os::Process::open(pid)?;
    let exe = process.path().context("无法核对进程路径")?;
    ensure!(
        client::same_path(
            &exe,
            Path::new(state["serverExe"].as_str().context("缺少本机服务位置")?)
        ) && state["serverStartUtcTicks"] == process.start_ticks()?
            && process.running()
            && os::listening(port, pid),
        "找不到原常规私服监听进程。"
    );
    let token = String::from_utf8(backend::read_limit(&root.join("state/admin-token"), 4096)?)?;
    let mut body = launch::response(
        launch::http(3)?
            .get(url.join("/admin/v1/players/1/partitions/troop")?)
            .bearer_auth(token.trim()),
        64 << 20,
    )?;
    ensure!(
        body["ok"] == true && process.running(),
        "无法读取常规私服主档阵容。"
    );
    Ok(body["data"]["json"].take())
}

fn roster(args: &Args, plan: &Value) -> Result<Option<tempfile::NamedTempFile>> {
    if !plan["savedTime"].is_null() || args.flag("UseStartingRoster") {
        return Ok(None);
    }
    let troop = troop(args)?;
    let ids: BTreeSet<_> = troop["chars"]
        .as_object()
        .context("主档干员列表缺失")?
        .values()
        .filter_map(|v| v["charId"].as_str())
        .filter(|s| {
            s.strip_prefix("char_").is_some_and(|id| {
                (1..=99).contains(&id.len())
                    && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        })
        .collect();
    ensure!(!ids.is_empty(), "未读到主档阵容，请明确选择初始阵容。");
    let mut file = tempfile::Builder::new()
        .suffix(".json")
        .tempfile_in(backend::subdirs(args.repo(), &["tmp", "history-rosters"])?)?;
    serde_json::to_writer(&mut file, &ids)?;
    file.flush()?;
    Ok(Some(file))
}

fn command(args: &Args, server: &Path) -> Result<Command> {
    let activity = args.req("EnterActivity")?;
    let slot = args.req("Slot")?;
    ensure!(
        history_key(activity) && history_key(slot),
        "活动或存档槽标识无效。"
    );
    let mut cmd = backend::command(server, args.repo());
    cmd.args([
        "--package",
        args.req("Package")?,
        "--history-activity",
        activity,
        "--history-assets",
        "windows",
        "--history-asset-root",
        args.req("AssetRoot")?,
        "--history-root",
        args.req("HistoryRoot")?,
        "--history-slot",
        slot,
    ]);
    Ok(cmd)
}

fn check(args: &Args, server: &Path) -> Result<Value> {
    let mut cmd = command(args, server)?;
    cmd.args(["--history-check", "--history-cache-only"]);
    if let Some(day) = args.get("Day") {
        ensure!(
            !args.flag("Rewards") && (1..=366).contains(&day.parse::<u16>()?),
            "漫游日期无效。"
        );
        cmd.args(["--history-day", day]);
    } else if args.flag("Rewards") {
        cmd.arg("--history-rewards");
    }
    let mut out = tempfile::tempfile_in(backend::subdirs(args.repo(), &["tmp"])?)?;
    let mut proc = cmd.stdout(out.try_clone()?).stdin(Stdio::null()).spawn()?;
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        if let Some(status) = proc.try_wait()? {
            ensure!(status.success(), "漫游检查失败，请查看任务日志。");
            break;
        }
        if Instant::now() > deadline {
            let _ = proc.kill();
            let _ = proc.wait();
            bail!("历史活动检查超时，未启动服务。")
        }
        sleep(Duration::from_millis(80));
    }
    use std::io::{Read, Seek};
    out.rewind()?;
    let mut data = Vec::new();
    out.take(16 << 20).read_to_end(&mut data)?;
    let plan: Value = dtnext_json::from_slice(&data)?;
    ensure!(
        plan["activity"] == args.req("EnterActivity")?
            && plan["slot"] == args.req("Slot")?
            && plan["time"] == args.req("ExpectedHistoryTime")?.parse::<i64>()?
            && plan["contentHash"] == args.req("ExpectedContentHash")?
            && plan["assets"]["manifestSha256"] == args.req("ExpectedManifestSha256")?
            && plan["assets"]["resVersion"] == args.req("ExpectedResourceVersion")?,
        "内容包、清单、资源或槽位时间已变化，请重新检查。"
    );
    Ok(plan)
}

fn wait_for_service(child: &mut Child, port: u16, plan: &Value, timeout: u64) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let web = launch::http(1)?;
    let base = format!("http://127.0.0.1:{port}");
    loop {
        ensure!(
            child.try_wait()?.is_none(),
            "漫游服务启动失败，请查看日志。"
        );
        if os::listening(port, child.id())
            && let Ok(time) =
                launch::response(web.get(format!("{base}/general/v1/server_time")), 8192)
            && let Ok(version) =
                launch::response(web.get(format!("{base}{}", launch::VERSION)), 8192)
            && time["status"] == 0
            && time["data"]["serverTime"] == plan["time"]
            && version["clientVersion"] == plan["assets"]["clientVersion"]
            && version["resVersion"] == plan["assets"]["resVersion"]
            && os::listening(port, child.id())
        {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "漫游未通过时钟和资源版本检查。");
        sleep(Duration::from_millis(180));
    }
}

fn stop(server: &mut Child) -> Result<()> {
    drop(server.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = server.try_wait()? {
            ensure!(status.success(), "漫游服务退出失败，请查看日志。");
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "漫游服务还在保存，未强制结束进程。"
        );
        sleep(Duration::from_millis(150));
    }
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let _lock = os::mutex(r"Local\DoctorateNext.HistoryLauncher", 0)?;
    let server = match std::env::var("DTNEXT_GUI_SERVEREXE") {
        Ok(path) if !path.is_empty() => backend::local(&path)?,
        _ => backend::tool_binary(args.repo(), "server")?,
    };
    ensure!(server.is_file(), "缺少 dtnext.exe，请先构建服务");
    let plan = check(args, &server)?;
    let game = client::game(args)?;
    let install = args
        .get("InstallStatePath")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            args.repo()
                .join("tools/il2cpp/bridge/loader/install.state.json")
        });
    let verify = || -> Result<()> {
        ensure!(
            client::bridge_status_at(&install, &game) == "registered",
            "游戏目录和桥安装状态不匹配。"
        );
        ensure!(os::processes("Arknights").is_empty(), "请先正常退出游戏。");
        ensure!(
            client::version(&game)? == plan["assets"]["clientVersion"],
            "当前客户端版本与此期不匹配。"
        );
        launch::supported(&game, b"historyResources", 64 << 20)
    };
    verify()?;
    let timeout = args.get("StartupTimeoutSeconds").unwrap_or("45").parse()?;
    ensure!((5..=180).contains(&timeout), "启动超时设置无效。");
    let roster = roster(args, &plan)?;
    let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    let mut cmd = command(args, &server)?;
    cmd.args([
        "--history-at",
        args.req("ExpectedHistoryTime")?,
        "--history-resource-version",
        args.req("ExpectedResourceVersion")?,
        "--listen",
        &format!("127.0.0.1:{port}"),
        "--history-parent-stdin",
        "--history-content-hash",
        args.req("ExpectedContentHash")?,
        "--history-manifest-sha256",
        args.req("ExpectedManifestSha256")?,
    ]);
    if let Some(file) = &roster {
        cmd.arg("--history-roster").arg(path_text(file.path()));
    }
    eprintln!("DTNEXT-PHASE 正在启动漫游服务并核对时钟和资源…");
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::from(std::io::stderr()))
        .spawn()?;
    let start = (|| {
        wait_for_service(&mut child, port, &plan, timeout)?;
        verify()?;
        let root = backend::local(args.req("HistoryRoot")?)?;
        let work = backend::subdirs(&root, &["launcher"])?;
        launch::switch(args.repo(), &game, &work, Some(port), true, false)
    })();
    drop(roster);
    let mut session = match start {
        Ok(s) => s,
        Err(e) => {
            stop(&mut child).context(format!("漫游启动失败：{e}"))?;
            return Err(e);
        }
    };
    eprintln!("DTNEXT-PHASE 历史活动正在运行，正常退出游戏后将自动停服并还原连接。");
    let exited = session.game.as_mut().context("游戏没有启动")?.wait();
    while !os::processes("Arknights").is_empty() {
        sleep(Duration::from_millis(500));
    }
    let saved = stop(&mut child);
    session.restore()?;
    saved?;
    exited?;
    Ok(json!({"activity":plan["activity"],"slot":plan["slot"],"time":plan["time"],"restored":true}))
}
