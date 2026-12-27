mod artifacts {
    use anyhow::{Context, Result, ensure};
    use serde_json::Value;
    use std::{
        collections::BTreeMap,
        fs,
        io::{BufRead, BufReader, Write},
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };
    use tempfile::NamedTempFile;

    fn source() -> (Option<String>, bool) {
        let commit = crate::git_head().ok();
        let clean = commit.is_some()
            && crate::git(&["status", "--porcelain", "--untracked-files=normal"])
                .is_ok_and(|status| status.is_empty());
        (commit, !clean)
    }

    fn stamp(
        id: &str,
        path: &Path,
        version: &str,
        commit: Option<&str>,
        dirty: bool,
    ) -> Result<()> {
        let (data, [stamp, sidecar]) =
            crate::version_stamp::local(Path::new("."), id, path, version, commit, dirty)?;
        fs::create_dir_all(stamp.parent().context("缺少版本目录")?)?;
        for dest in [stamp, sidecar] {
            let mut file = NamedTempFile::new_in(dest.parent().context("缺少产物目录")?)?;
            writeln!(file, "{data}")?;
            file.persist(dest)?;
        }
        Ok(())
    }

    pub(crate) fn build(cmd: &mut Command, plan: bool) -> Result<BTreeMap<String, PathBuf>> {
        build_with_args(cmd, plan, &[])
    }

    pub(crate) fn build_with_args(
        cmd: &mut Command,
        plan: bool,
        rustc_args: &[&str],
    ) -> Result<BTreeMap<String, PathBuf>> {
        let mut bins = BTreeMap::new();
        if !plan {
            cmd.arg("--message-format=json-render-diagnostics");
        }
        if !rustc_args.is_empty() {
            cmd.arg("--").args(rustc_args);
        }
        if plan {
            crate::execute(cmd, true)?;
            return Ok(bins);
        }
        let before = source();
        let mut rebuilt = BTreeMap::new();
        let mut child = cmd
            .stdout(Stdio::piped())
            .spawn()
            .context("无法启动 Cargo 构建")?;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line?;
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                eprintln!("{line}");
                continue;
            };
            match event["reason"].as_str() {
                Some("compiler-message") => {
                    if let Some(text) = event["message"]["rendered"].as_str() {
                        eprint!("{text}");
                    }
                }
                Some("compiler-artifact") => {
                    let dll = event["filenames"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|s| Path::new(s).ends_with("il2cpp_bridge.dll"));
                    for path in event["executable"]
                        .as_str()
                        .into_iter()
                        .chain(dll)
                        .map(Path::new)
                    {
                        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        if !path.is_file() {
                            continue;
                        }
                        bins.insert(name.to_owned(), path.to_owned());
                        // fresh 产物沿用原构建来源，不能被当前分支覆盖。
                        if event["fresh"] != false {
                            continue;
                        }
                        let Some(tool) = crate::tools().find(|t| t.desktop && t.bin() == name)
                        else {
                            continue;
                        };
                        if let Some(version) = event["package_id"]
                            .as_str()
                            .and_then(|s| s.rsplit_once(['@', '#']))
                            .map(|(_, v)| v)
                            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                        {
                            rebuilt.insert(tool.id, (path.to_owned(), version.to_owned()));
                        }
                    }
                }
                _ => {}
            }
        }
        let status = child.wait()?;
        ensure!(status.success(), "Cargo 构建失败 ({status})");
        if !rebuilt.is_empty() {
            let after = source();
            let commit = if before.0 == after.0 {
                before.0.as_deref()
            } else {
                None
            };
            let dirty = before.1 || after.1 || commit.is_none();
            for (id, (path, version)) in rebuilt {
                if let Err(err) = stamp(id, &path, &version, commit, dirty) {
                    eprintln!("未能记录 {id} 构建来源，仍可通过文件指纹识别。{err:#}");
                }
            }
        }
        Ok(bins)
    }
}
mod check;
mod client_bridge;
mod client_restore {
    use anyhow::Result;
    use clap::{Parser, ValueEnum};
    use std::path::PathBuf;

    #[derive(Clone, Copy, ValueEnum)]
    enum Kind {
        Loader,
        Capture,
    }

    /// 根据本仓库的安装记录恢复客户端原文件。默认仅检查，保留备份与配置。
    #[derive(Parser)]
    #[command(bin_name = "cargo xtask client-restore", no_binary_name = true)]
    struct Options {
        component: Kind,
        /// 必须与安装记录一致的本机绝对路径
        #[arg(long)]
        game_dir: PathBuf,
        /// 正常退出游戏和启动器后，确认执行恢复
        #[arg(long)]
        apply: bool,
    }

    pub(crate) fn run(args: &[String]) -> Result<()> {
        let options = Options::parse_from(args);
        #[cfg(windows)]
        {
            use dtnext_client_bridge::restore::{ComponentKind, restore};
            let component = match options.component {
                Kind::Loader => ComponentKind::Loader,
                Kind::Capture => ComponentKind::Capture,
            };
            restore(
                &std::env::current_dir()?,
                component,
                &options.game_dir,
                options.apply,
                |line| println!("{line}"),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = options;
            anyhow::bail!("客户端文件恢复仅适用于 Windows")
        }
    }
}
mod gui;
mod maintenance;
mod navigation;
mod release;
mod scaffold;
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
  context <端点>                          汇总处理链、规则调用、状态读写、同类端点及检查建议
  locate <路径或处理器>                    从契约定位处理分支、规则和提交策略
  examples <关键词>                       查找同类端点及其契约位置
  impact [符号、文件或包 | --all]         默认分析当前改动，--all 按依赖方总数排列仓库内的包
  state <分区> [--path 路径]              查找分区读写位置，可限定目录或文件
  coupling [--commits N] [--path 路径]     统计经常共同变更的文件
  hotspots [--commits N] [--path 路径]     按包汇总变更频率、依赖方与跨包共改
  以上查询支持 --json、--limit N 和 --help，不构建服务端。
  scaffold <endpoint|activity> <目标>      预览接入骨架，--out 新目录 分文件输出
  check [--plan] [--offline] [--dependents] [目标 ...]  按改动或指定目标检查，可追加一层直接依赖方
  build [工具... | --server-only] [--release]  构建主工作区，另支持 --production
  run [--offline] [工具] [参数 ...]       默认 server，工具名也可直接作为子命令
  gui [--check | --build-only]           构建或打开桌面窗口
  client-plugins [--game-dir 路径]         检查客户端插件
  client-test <计划.json> [参数]           批量验收本地客户端，--help 查看计划格式（Python 3）
  client-bridge <build|install|update> ...  构建、安装或更新客户端桥
  client-restore <loader|capture> --game-dir 路径 [--apply]  检查或恢复原始客户端文件
  kb <list|show|search|rebuild-index>      查看、检索本地 PRTS 快照或重建索引
  kb generate --package <发行目录> [--write]  从 PRTS 生成并校验业务表（默认不写入）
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

// 只替换开发版服务端的最终链接器，依赖和构建脚本继续使用原工具链与缓存。
fn build_command(dev_server: bool) -> Result<(Command, &'static [&'static str])> {
    let mut cmd = cargo()?;
    if dev_server && has_local_lld() {
        cmd.arg("rustc");
        return Ok((
            cmd,
            &[
                "-Clinker=rust-lld",
                "-Clinker-flavor=ld.lld",
                "-Clink-self-contained=yes",
            ],
        ));
    }
    cmd.arg("build");
    Ok((cmd, &[]))
}

fn has_local_lld() -> bool {
    if !cfg!(windows)
        || [
            "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER",
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS",
        ]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|v| !v.is_empty()))
    {
        return false;
    }
    let Ok(repo) = env::current_dir() else {
        return false;
    };
    let workspace = Workspace::discover(&repo);
    if !workspace.local {
        return false;
    }
    let mut rustc = Command::new(workspace.cargo.with_file_name("rustc.exe"));
    if workspace.configure(&mut rustc).is_err() {
        return false;
    }
    let Ok(output) = rustc.args(["--print", "target-libdir"]).output() else {
        return false;
    };
    let path = String::from_utf8_lossy(&output.stdout);
    let lib = Path::new(path.trim());
    output.status.success()
        && lib.ends_with("x86_64-pc-windows-gnu/lib")
        && lib.join("self-contained/libmingw32.a").is_file()
        && lib.with_file_name("bin/rust-lld.exe").is_file()
}

fn scratch_dir(prefix: &str) -> Result<tempfile::TempDir> {
    let root = env::current_dir()?.join("tmp");
    fs::create_dir_all(&root)?;
    Ok(tempfile::Builder::new().prefix(prefix).tempdir_in(root)?)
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
        return Err(anyhow::Error::msg(status));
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
    /// 仅构建服务端。Windows 本地 GNU 开发版优先用 Rust LLD，显式链接器配置优先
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
        let server_only = options.server_only || options.tools == ["server"];
        let (mut cmd, rustc_args) = build_command(server_only && !options.release)?;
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
            if server_only {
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
        let bins = artifacts::build_with_args(&mut cmd, options.plan, rustc_args)?;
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
    let (mut cmd, rustc_args) = build_command(id == "server")?;
    ensure!(
        selected.windows.extension().is_some_and(|e| e == "exe"),
        "{id} 只能构建，不能运行"
    );
    let bin = selected.bin();
    cmd.args(["-p", selected.package, "--bin", bin]);
    if offline {
        cmd.arg("--offline");
    }
    let mut bins = artifacts::build_with_args(&mut cmd, plan, rustc_args)?;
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
    let result = dispatch();
    if let Err(error) = &result
        && let Some(status) = error.downcast_ref::<std::process::ExitStatus>()
    {
        std::process::exit(status.code().unwrap_or(1));
    }
    result
}

fn dispatch() -> Result<()> {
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
        "context" | "locate" | "examples" | "impact" | "state" | "coupling" | "hotspots" => navigation::run(&args),
        "scaffold" => scaffold::run(rest),
        "check" => check::run(rest),
        "client-bridge" => client_bridge::run(rest),
        "client-restore" => client_restore::run(rest),
        "contract" => contract(rest),
        "gui" => gui::run(rest),
        "bench-multi" => maintenance::bench_multi(rest),
        "autochess-schema" => maintenance::autochess_schema(rest),
        "release" => release::run(rest),
        "client-plugins" => client_plugins(rest),
        "client-test" => execute(Command::new("python").arg("scripts/client_test.py").args(rest), false),
        "run" => run(rest),
        _ => run(&args),
    }
}
