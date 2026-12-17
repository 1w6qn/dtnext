mod artifacts;
mod check;
mod client_bridge;
mod client_restore;
mod gui;
mod kb;
mod maintenance;
mod release;

use anyhow::{Context, Result, ensure};
use std::{env, fs, path::Path, process::Command};

struct Tool {
    id: &'static str,
    package: &'static str,
    windows: &'static Path,
    desktop: bool,
    service: bool,
    unix: Option<&'static str>,
    check_help: bool,
}

impl Tool {
    fn bin(&self) -> &'static str {
        self.windows.file_stem().unwrap().to_str().unwrap()
    }
}

fn tools() -> impl Iterator<Item = Tool> {
    use std::sync::LazyLock;
    static CATALOG: LazyLock<Vec<serde_json::Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../catalog.json")).expect("工具清单格式错误")
    });
    CATALOG.iter().map(|row| Tool {
        id: row["id"].as_str().expect("缺少工具 ID"),
        package: row["package"].as_str().expect("缺少 Cargo 包名"),
        windows: Path::new(row["windows"].as_str().expect("缺少 Windows 产物路径")),
        desktop: row["desktop"] == true,
        service: row["service"] == true,
        unix: row["unix"].as_str(),
        check_help: row["checkHelp"] != false,
    })
}

fn tool(id: &str) -> Option<Tool> {
    tools().find(|t| t.id == id)
}

fn help() {
    println!(
        "DoctorateNext · cargo xtask
  check [--plan] [--offline] [目标 ...]   按改动或指定包、工具、文件选择检查
  build [工具... | --server-only] [--release]  构建主工作区，另支持 --production
  run [--offline] [工具] [参数 ...]       默认 server，工具名也可直接作为子命令
  gui [--check | --build-only | --history]  构建或打开桌面端
  client-plugins [--game-dir 路径]         检查客户端插件
  client-bridge <build|install|update> ...  构建、安装或更新客户端桥
  client-restore <loader|capture> --game-dir 路径 [--apply]  检查或恢复原始客户端文件
  kb rebuild-index [--output-path 路径]    从本地 PRTS 快照重建索引
  contract [--check | --report | --route-index]  默认重新生成契约
  contract type-map [--reference 目录] [--check]  默认读取 ARKNIGHTS_REF
  bench-multi | autochess-schema          使用 --help 查看参数
  release <build|desktop|management|third-party|verify-assets> [参数 ...]
构建和运行支持 --plan 预览与 --offline 离线构建。发布参数见 cargo xtask release --help。
工具  {}",
        tools()
            .filter(|t| t.windows.extension().is_some_and(|e| e == "exe"))
            .map(|t| t.id)
            .collect::<Vec<_>>()
            .join(", ")
    );
}

// Cargo 启动 xtask 时会继承宿主 rustup 的选择。只给工作区子进程切换工具链。
fn workspace_env(cmd: &mut Command) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let home = root.join("tmp/rust/cargo");
    if cfg!(windows) && home.join("bin/cargo.exe").is_file() {
        let temp = root.join("tmp/temp");
        let mut paths = vec![
            home.join("bin"),
            r"D:\Program Files\msys64\mingw64\bin".into(),
        ];
        paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        cmd.env("PATH", env::join_paths(paths).expect("无效的 PATH"))
            .env("CARGO_HOME", &home)
            .env("RUSTUP_HOME", root.join("tmp/rust/rustup"))
            .env("CARGO", home.join("bin/cargo.exe"))
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUSTC")
            .env("TMP", &temp)
            .env("TEMP", temp);
    }
}

fn host_cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn cargo() -> Command {
    let local = Path::new("tmp/rust/cargo/bin/cargo.exe");
    let mut cmd = if cfg!(windows) && local.is_file() {
        Command::new(local)
    } else {
        host_cargo()
    };
    workspace_env(&mut cmd);
    cmd
}

fn execute(cmd: &mut Command, plan: bool) -> Result<()> {
    if plan {
        let program = Path::new(cmd.get_program());
        print!(
            "{}",
            program.file_name().unwrap_or_default().to_string_lossy()
        );
        for arg in cmd.get_args() {
            let s = arg.to_string_lossy();
            if s.is_empty() || s.contains(char::is_whitespace) {
                print!(" {s:?}");
            } else {
                print!(" {s}");
            }
        }
        println!();
        return Ok(());
    }
    let status = cmd
        .status()
        .with_context(|| format!("无法启动 {}", cmd.get_program().to_string_lossy()))?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|s| s == flag)
}

#[derive(clap::Parser)]
#[command(bin_name = "cargo xtask build", no_binary_name = true)]
struct Build {
    /// 指定一个或多个工具，默认构建主工作区
    #[arg(conflicts_with_all = ["server_only","production"])]
    tools: Vec<String>,
    #[arg(long, conflicts_with = "production")]
    server_only: bool,
    #[arg(long, conflicts_with = "production")]
    release: bool,
    /// 锁定依赖，仅构建服务端和资源打包器
    #[arg(long)]
    production: bool,
    #[arg(long)]
    target_dir: Option<std::path::PathBuf>,
    #[arg(long)]
    offline: bool,
    #[arg(long)]
    plan: bool,
}

fn build(args: &[String]) -> Result<()> {
    use clap::Parser;
    let options = Build::parse_from(args);
    let proxy = options.tools.iter().any(|id| id == "loader-dll");
    let cargo_tools: Vec<&String> = options
        .tools
        .iter()
        .filter(|id| *id != "loader-dll")
        .collect();
    if proxy && options.production {
        anyhow::bail!("loader-dll 不能与 --production 同时使用");
    }
    if !cargo_tools.is_empty() || !proxy {
        let mut cmd = cargo();
        cmd.arg("build");
        if let Some(dir) = &options.target_dir {
            cmd.arg("--target-dir").arg(dir);
        }
        if options.offline {
            cmd.arg("--offline");
        }
        if options.production {
            cmd.args([
                "--locked",
                "--profile",
                "production",
                "-p",
                "dtnext-bin",
                "-p",
                "data-package",
            ]);
        } else {
            if options.server_only {
                cmd.args(["-p", "dtnext-bin", "--bin", "dtnext"]);
            } else if options.tools.is_empty() {
                cmd.arg("--workspace");
            } else {
                for id in &cargo_tools {
                    ensure!(*id != "gui", "请使用 cargo xtask gui --build-only");
                    let selected = tool(id).with_context(|| format!("未知构建目标 {id}"))?;
                    cmd.args(["-p", selected.package]);
                }
            }
            if options.release {
                cmd.arg("--release");
            }
        }
        let bins = artifacts::build(&mut cmd, options.plan)?;
        if options.production && !options.plan {
            for name in ["dtnext", "data-package"] {
                let path = bins
                    .get(name)
                    .with_context(|| format!("Cargo 未返回 {name} 产物"))?;
                let (size, digest) = artifacts::digest(path)?;
                println!("{name}  {size} B  {digest}  {}", path.display());
            }
        }
    }
    if proxy {
        let repo = env::current_dir()?;
        if options.plan {
            let mut cmd = dtnext_client_bridge::proxy_build_command(&repo)?;
            execute(&mut cmd, true)?;
        } else {
            dtnext_client_bridge::build_proxy(&repo)?;
        }
    }
    Ok(())
}

fn contract(args: &[String]) -> Result<()> {
    let mut cmd = cargo();
    cmd.args(["run", "-q", "-p", "contract-gen"]);
    if has(args, "--offline") {
        cmd.arg("--offline");
    }
    let forwarded: Vec<_> = args
        .iter()
        .map(String::as_str)
        .filter(|s| !matches!(*s, "--offline" | "--plan"))
        .collect();
    cmd.arg("--").args(&forwarded);
    if forwarded.first() == Some(&"type-map")
        && !forwarded
            .iter()
            .any(|s| *s == "--reference" || s.starts_with("--reference="))
    {
        if let Some(path) = env::var_os("ARKNIGHTS_REF") {
            cmd.arg("--reference").arg(path);
        }
    }
    execute(&mut cmd, has(args, "--plan"))
}

fn run(args: &[String]) -> Result<()> {
    let (mut plan, mut offline) = (false, false);
    let mut id = None;
    let mut forwarded = Vec::new();
    let mut iter = args.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        match arg {
            "--plan" => plan = true,
            "--offline" if id.is_none() => offline = true,
            "--" => {
                forwarded.extend(iter);
                break;
            }
            _ if id.is_none() => id = Some(arg),
            _ => forwarded.push(arg),
        }
    }
    let id = id.unwrap_or("server");
    if id == "gui" {
        if plan {
            forwarded.push("--plan");
        }
        if offline {
            forwarded.push("--offline");
        }
        return gui::run(&forwarded.into_iter().map(String::from).collect::<Vec<_>>());
    }
    let selected =
        tool(id).with_context(|| format!("未知工具「{id}」。运行 cargo xtask help 查看用法。"))?;
    let mut cmd = cargo();
    ensure!(
        selected.windows.extension().is_some_and(|e| e == "exe"),
        "{id} 只能构建，不能运行"
    );
    let bin = selected.bin();
    cmd.args(["build", "-p", selected.package, "--bin", bin]);
    if offline {
        cmd.arg("--offline");
    }
    let mut bins = artifacts::build(&mut cmd, plan)?;
    let path = if plan {
        bin.into()
    } else {
        bins.remove(bin)
            .with_context(|| format!("Cargo 未返回 {bin} 产物"))?
    };
    let mut program = Command::new(path);
    workspace_env(&mut program);
    if id == "server"
        && !forwarded
            .iter()
            .any(|s| *s == "--config" || s.starts_with("--config="))
    {
        program.args(["--config", "config/dtnext.toml"]);
    }
    execute(program.args(forwarded), plan)
}

fn client_plugins(args: &[String]) -> Result<()> {
    let plan = has(args, "--plan");
    let mut cmd = Command::new(gui::executable());
    cmd.args(["--desktop-job", "client-plugins", "-CheckOnly"]);
    let mut args = args.iter().filter(|s| *s != "--plan");
    if let Some(flag) = args.next() {
        ensure!(
            flag == "--game-dir" && args.clone().count() == 1,
            "用法 cargo xtask client-plugins [--game-dir 路径]"
        );
        cmd.arg("-GameDir").arg(args.next().unwrap());
    }
    if !plan && !gui::executable().is_file() {
        gui::run(&["--build-only".into()])?;
    }
    execute(&mut cmd, plan)
}

fn main() -> Result<()> {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    if cfg!(windows) && Path::new("tmp/rust/cargo/bin/cargo.exe").is_file() {
        fs::create_dir_all("tmp/temp")?;
    }
    let args: Vec<_> = env::args().skip(1).collect();
    let Some((task, rest)) = args.split_first() else {
        help();
        return Ok(());
    };
    match task.as_str() {
        "help" | "--help" | "-h" => {
            help();
            Ok(())
        }
        "build" => build(rest),
        "check" => check::run(rest),
        "client-bridge" => client_bridge::run(rest),
        "client-restore" => client_restore::run(rest),
        "kb" => kb::run(rest),
        "contract" => contract(rest),
        "gui" => gui::run(rest),
        "bench-multi" => maintenance::bench_multi(rest),
        "autochess-schema" => maintenance::autochess_schema(rest),
        "release" => release::run(rest),
        "client-plugins" => client_plugins(rest),
        "run" => run(rest),
        _ => run(&args),
    }
}

