use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, ExitCode},
};

use anyhow::{Context, Result, ensure};
use clap::Parser;

#[derive(Parser)]
#[command(
    name = "battle-solver realtime",
    about = "控制真实客户端中的 Lua 演习求解（不启动游戏，不复验离线候选）",
    after_help = "例如：battle-solver realtime --bridge D:/tools/il2cpp-bridge.exe --expected-pid 1234 start --stage main_01-07"
)]
struct Args {
    /// il2cpp-bridge CLI 的绝对路径。
    #[arg(long)]
    bridge: PathBuf,
    /// 必须是当前已加载 DTNext 桥的游戏 PID。
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    expected_pid: u32,
    /// 逐次保存现场策略及桥命令回执，不覆盖早先记录。
    #[arg(long)]
    record_dir: Option<PathBuf>,
    /// 传给桥的子命令：start、status、verify 或 stop。
    #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
    command: Vec<OsString>,
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let args = Args::try_parse_from(std::iter::once("battle-solver realtime".into()).chain(args))
        .unwrap_or_else(|error| error.exit());
    ensure!(
        args.bridge.is_absolute() && args.bridge.is_file(),
        "--bridge 必须是现有可执行文件的绝对路径"
    );
    let verb = args.command[0].to_str().unwrap_or_default();
    ensure!(
        matches!(verb, "start" | "status" | "verify" | "stop"),
        "不支持的 Lua 演习子命令：{verb}"
    );
    let mut command = Command::new(args.bridge);
    command
        .arg("client-solver")
        .arg("--expected-pid")
        .arg(args.expected_pid.to_string())
        .args(&args.command);
    let status = if let Some(dir) = &args.record_dir {
        use std::io::Write;
        std::fs::create_dir_all(dir)?;
        let stamp = crate::practice::now_ns()?;
        let output = command.output().context("无法运行客户端 Lua 求解桥")?;
        let state = serde_json::from_slice::<serde_json::Value>(&output.stdout).ok();
        crate::practice::write(dir, &format!("{stamp}-{verb}.json"), &serde_json::json!({
            "expectedPid":args.expected_pid,"command":args.command,"startedNs":stamp.to_string(),
            "exitCode":output.status.code(),"state":state,"stderr":String::from_utf8_lossy(&output.stderr)
        }))?;
        std::io::stdout().write_all(&output.stdout)?;
        std::io::stderr().write_all(&output.stderr)?;
        output.status
    } else {
        command.status().context("无法运行客户端 Lua 求解桥")?
    };
    Ok(ExitCode::from(
        status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(2),
    ))
}

#[cfg(test)]
mod tests {
    use super::Args;
    use clap::Parser;

    #[test]
    fn forwards_bridge_flags_without_interpreting_them() {
        let args = Args::try_parse_from([
            "realtime",
            "--bridge",
            "D:/Program Files/il2cpp-bridge.exe",
            "--expected-pid",
            "731",
            "start",
            "--stage",
            "main_01-07",
            "--difficulty",
            "2",
            "--skip-story",
        ])
        .unwrap();
        assert_eq!(args.expected_pid, 731);
        assert_eq!(
            args.command,
            [
                "start",
                "--stage",
                "main_01-07",
                "--difficulty",
                "2",
                "--skip-story"
            ]
        );
    }

    #[test]
    fn rejects_absent_or_zero_pid() {
        assert!(Args::try_parse_from(["realtime", "--bridge", "D:/bridge.exe", "status"]).is_err());
        assert!(
            Args::try_parse_from([
                "realtime",
                "--bridge",
                "D:/bridge.exe",
                "--expected-pid",
                "0",
                "stop",
            ])
            .is_err()
        );
    }
}
