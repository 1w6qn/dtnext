use super::{
    Args, backend, create_file, fs, game, local_drive, os, path_text, same_path,
    tool::{self, Purpose},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::{Cursor, Read},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

fn read(dir: &Path, name: &str, max: u64) -> Result<Vec<u8>> {
    let file = dir.join(name);
    ensure!(file.is_file() && os::plain(&file), "导入文件无效。");
    backend::read_limit(&file, max)
}

fn roster(capture: &Path, out: &Path) -> Result<Value> {
    let bytes = read(capture, "save.json", 8 << 20)?;
    let doc: Value = dtnext_json::from_slice(&bytes)?;
    ensure!(
        dtnext_json::fits_depth(&doc, 50),
        "干员名单嵌套层数超过上限。"
    );
    let chars = doc
        .as_object()
        .filter(|c| (1..=3000).contains(&c.len()))
        .context("官服未返回有效干员名单。")?;
    let id = regex::Regex::new(r"(?i)^char_[a-z0-9_]+$")?;
    for (key, row) in chars {
        ensure!(
            !key.is_empty()
                && key.bytes().all(|c| c.is_ascii_digit())
                && row["charId"].as_str().is_some_and(|s| id.is_match(s)),
            "干员名单结构不受支持，未导入。"
        );
    }
    create_file(
        &out.join("roster.json"),
        &serde_json::to_vec(&json!({"troop":{"chars":chars}}))?,
    )?;
    Ok(json!({"kind":"Roster","count":chars.len(),"file":"roster.json"}))
}

fn replay(capture: &Path, out: &Path) -> Result<Value> {
    let stage = String::from_utf8(read(capture, "stage", 120)?)?;
    ensure!(
        !stage.is_empty()
            && stage
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
        "缺少有效的关卡 ID。"
    );
    let mut encoded = read(capture, "replay.b64", 16 << 20)?;
    encoded.retain(|c| !c.is_ascii_whitespace());
    let bytes = STANDARD.decode(encoded)?;
    ensure!(bytes.starts_with(b"PK"), "录像不是可识别的原生 ZIP。");
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes))?;
    // zip 2 会隐藏同名条目，需核对中央目录记录的原始条数。
    let end = bytes
        .len()
        .checked_sub(22 + zip.comment().len())
        .context("录像 ZIP 不完整。")?;
    let tail = &bytes[end..];
    ensure!(
        tail.starts_with(b"PK\x05\x06")
            && zip.offset() == 0
            && u16::from_le_bytes([tail[10], tail[11]]) as usize == zip.len(),
        "录像 ZIP 目录异常或包含重复条目。"
    );
    let entry = zip
        .by_name("default_entry")
        .context("录像缺少唯一有效的 default_entry。")?;
    let size = entry.size();
    ensure!(
        entry.is_file() && (2..=16 << 20).contains(&size),
        "录像缺少唯一有效的 default_entry。"
    );
    let mut journal = Vec::new();
    entry.take(size + 1).read_to_end(&mut journal)?;
    ensure!(journal.len() as u64 == size, "录像解压大小异常。");
    let doc: Value = dtnext_json::from_slice(&journal)?;
    ensure!(
        doc.as_object().is_some_and(|v| !v.is_empty()) && dtnext_json::fits_depth(&doc, 80),
        "录像内容不是可检查的 JSON。"
    );
    create_file(&out.join("replay.json"), &journal)?;
    create_file(&out.join("BattleReplay.zip"), &bytes)?;
    Ok(json!({"kind":"Replay","stage":stage,"file":"replay.json","nativeFile":"BattleReplay.zip"}))
}

fn invoke(cli: &Path, code: &str) -> Result<()> {
    let status = backend::command(cli, cli.parent().context("桥工具目录无效")?)
        .args([
            "--pipe",
            r"\\.\pipe\dtnext-il2cpp-bridge",
            "lua-eval",
            "--chunk",
            "gui-official-import",
            "--code",
            code,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(
        status.success(),
        "连接客户端桥失败。请确认桥已安装并启用 local-service 插件。"
    );
    Ok(())
}

fn state(capture: &Path) -> String {
    read(capture, "state", 128)
        .ok()
        .and_then(|s| String::from_utf8(s).ok())
        .unwrap_or_default()
}

fn wait(
    capture: &Path,
    cancel: &Path,
    process: &os::Process,
    seconds: u64,
    is_roster: bool,
) -> Result<()> {
    let start = Instant::now();
    let mut announced = false;
    loop {
        ensure!(!cancel.try_exists()?, "已取消导入。");
        ensure!(process.running(), "游戏已退出，导入已取消。");
        match state(capture).as_str() {
            "ready" => return Ok(()),
            "login-required" => bail!("请先停在官服原生登录页，然后点读取干员。"),
            "official-required" => bail!("请切换到官服并进入大厅，再读取录像。"),
            "busy" => bail!("同类导入仍在等待，请稍后重试。"),
            "cancelled" => bail!("客户端切换了服务器，已取消。"),
            "missing-replay" => bail!("这次官服响应没有录像，请选择已有记录的关卡。"),
            "request-failed" => bail!("官服没有成功返回录像。"),
            "too-large" => bail!("导入数据超过大小上限。"),
            "hook-failed" => bail!("此版本客户端的读取接口未通过验证，未导入。"),
            "timeout" => bail!("等待官方客户端返回数据超时。"),
            "" => ensure!(
                start.elapsed() < Duration::from_secs(8),
                "客户端未准备好。请确认安装的客户端桥支持官服导入。"
            ),
            "armed" => {
                if !announced {
                    let message = if is_roster {
                        "请在游戏的官服登录页使用其提供的密码、扫码或短信验证码方式登录，直到进入大厅。"
                    } else {
                        "请在已登录的官服客户端打开一次有代理记录的关卡录像。不会上传或保存新的官服录像。"
                    };
                    eprintln!("DTNEXT-PHASE {message}");
                    announced = true;
                }
            }
            _ => bail!("未收到可用的官方数据，没有生成导入文件。"),
        }
        ensure!(
            start.elapsed() < Duration::from_secs(seconds + 8),
            "等待官方客户端返回数据超时。"
        );
        std::thread::sleep(Duration::from_millis(180));
    }
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let (symbol, method, is_roster) = match args.req("Kind")? {
        "Roster" => ("DTNEXT_OFFICIAL_SAVE", "startRoster", true),
        "Replay" => ("DTNEXT_OFFICIAL_REPLAY", "start", false),
        _ => bail!("不支持的导入类型。"),
    };
    let timeout: u64 = args.get("TimeoutSeconds").unwrap_or("180").parse()?;
    ensure!((15..=300).contains(&timeout), "等待时长应为 15 到 300 秒。");
    let game = game(args)?;
    let processes = os::processes("Arknights");
    let [pid] = processes.as_slice() else {
        bail!("请仅运行所选目录的官服客户端。")
    };
    let process = os::Process::open(*pid)?;
    ensure!(
        process
            .path()
            .is_some_and(|p| same_path(&p, &game.join("Arknights.exe"))),
        "请仅运行所选目录的官服客户端。"
    );
    let cli = tool::resolve(args.repo(), &game, Purpose::Runtime)?;
    let parent = args.repo().join("run/native-gpui/reports");
    let out = Path::new(args.req("OutputDir")?);
    ensure!(
        local_drive(out)
            && os::plain(out)
            && out.is_dir()
            && out.canonicalize()?.parent() == Some(parent.as_path()),
        "导入目录不属于 DTNext 的本地报告目录。"
    );
    let cancel = out.join("cancel");
    ensure!(!cancel.try_exists()?, "已取消导入。");
    let capture = out.join(format!("capture-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&capture)?;
    let path = path_text(&capture);
    let mut eq = "=".to_owned();
    while path.contains(&format!("]{eq}]")) {
        eq.push('=');
    }
    let path = format!("[{eq}[{path}]{eq}]");
    let result = (|| {
        invoke(
            &cli,
            &format!(
                "if {symbol} and {symbol}.{method} then {symbol}:{method}({path},{timeout}) end"
            ),
        )?;
        wait(&capture, &cancel, &process, timeout, is_roster)?;
        ensure!(!cancel.try_exists()?, "已取消导入。");
        if is_roster {
            roster(&capture, out)
        } else {
            replay(&capture, out)
        }
    })();
    if matches!(state(&capture).as_str(), "" | "armed") && process.running() {
        let _ = invoke(
            &cli,
            &format!("if {symbol} then {symbol}:cancel({path}) end"),
        );
    }
    for name in ["state", "stage", "save.json", "replay.b64"] {
        let _ = fs::remove_file(capture.join(name));
    }
    fs::remove_dir(&capture).context("清理导入临时目录失败。")?;
    result
}
