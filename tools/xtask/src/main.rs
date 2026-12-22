mod artifacts;
mod check;
mod client_bridge;
mod client_restore;
mod gui;
mod maintenance;
mod release;
#[path = "shared/catalog.rs"]
pub mod tool_catalog;
#[path = "shared/toolchain.rs"]
mod toolchain;
#[path = "shared/version_stamp.rs"]
mod version_stamp;

use anyhow::{Context, Result, ensure};
use std::{env, fs, path::Path, process::Command};

use tool_catalog::{tool, tools};
use toolchain::Workspace;

fn help() {
    println!(
        "DoctorateNext · cargo xtask
  check [--plan] [--offline] [目标 ...]   按改动或指定包、工具、文件选择检查
  build [工具... | --server-only] [--release]  构建主工作区，另支持 --production
  run [--offline] [工具] [参数 ...]       默认 server，工具名也可直接作为子命令
  gui [--check | --build-only]           构建或打开桌面窗口
  client-plugins [--game-dir 路径]         检查客户端插件
  client-bridge <build|install|update> ...  构建、安装或更新客户端桥
  client-restore <loader|capture> --game-dir 路径 [--apply]  检查或恢复原始客户端文件
  kb <list|show|search|rebuild-index>      查看、检索本地 PRTS 快照或重建索引
  kb <status|sync>                        比对远端修订号或增量同步 PRTS
  contract [--check | --report | --route-index]  默认重新生成契约
  contract type-map [--reference 目录] [--check]  默认读取 ARKNIGHTS_REF
  bench-multi | autochess-schema          使用 --help 查看参数
  release <build|desktop|management|notes|verify-assets> [参数 ...]
构建和运行支持 --plan 预览与 --offline 离线构建。发布参数见 cargo xtask release --help。
工具  {}",
        tools()
            .filter(|t| t.windows.extension().is_some_and(|e| e == "exe"))
            .map(|t| t.id)
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn git(args: &[&str]) -> Result<Vec<u8>> {
    let root = env::current_dir()?.to_string_lossy().replace('\\', "/");
    let output = Command::new("git")
        .args([
            "-c",
            &format!("safe.directory={root}"),
            "-c",
            "core.safecrlf=false",
        ])
        .args(args)
        .output()
        .context("无法启动 Git")?;
    ensure!(
        output.status.success(),
        "Git {} 失败，{}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

fn git_head() -> Result<String> {
    Ok(String::from_utf8(git(&["rev-parse", "--verify", "HEAD"])?)?
        .trim()
        .to_owned())
}

fn cargo() -> Result<Command> {
    let repo = env::current_dir()?;
    let workspace = Workspace::discover(&repo);
    let mut cmd = Command::new(&workspace.cargo);
    workspace.configure(&mut cmd)?;
    Ok(cmd)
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
    const PRODUCTION: [&str; 2] = ["server", "data-package"];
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
        let mut cmd = cargo()?;
        cmd.arg("build");
        if let Some(dir) = &options.target_dir {
            cmd.arg("--target-dir").arg(dir);
        }
        if options.offline {
            cmd.arg("--offline");
        }
        if options.production {
            cmd.args(["--locked", "--profile", "production"]);
            for id in PRODUCTION {
                cmd.args(["-p", tool_catalog::required(id).package]);
            }
        } else {
            if options.server_only {
                let server = tool_catalog::required("server");
                cmd.args(["-p", server.package, "--bin", server.bin()]);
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
            for id in PRODUCTION {
                let name = tool_catalog::required(id).bin();
                let path = bins
                    .get(name)
                    .with_context(|| format!("Cargo 未返回 {name} 产物"))?;
                let (size, digest) = version_stamp::digest(path)?;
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
    let mut cmd = cargo()?;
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
    let mut cmd = cargo()?;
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
    Workspace::discover(&env::current_dir()?).configure(&mut program)?;
    if id == "server"
        && !forwarded
            .iter()
            .any(|s| *s == "--config" || s.starts_with("--config=") || s.starts_with("-c"))
        && Path::new("config/dtnext.toml").try_exists()?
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
    if Workspace::discover(&env::current_dir()?).local {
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

