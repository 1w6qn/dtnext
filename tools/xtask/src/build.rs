use crate::{
    CargoOptions, Workspace, artifacts, client_bridge, execute, gui, tool,
    tool_catalog::{self, Tool},
    version_stamp,
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const PRODUCTION: [&str; 2] = ["server", "data-package"];

// 只替换开发版服务端的最终链接器，依赖和构建脚本继续使用原工具链与缓存。
fn build_command(
    workspace: &Workspace<'_>,
    dev_server: bool,
) -> Result<(Command, &'static [&'static str])> {
    let mut cmd = workspace.cargo_command()?;
    if dev_server && has_local_lld(workspace) {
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

fn has_local_lld(workspace: &Workspace<'_>) -> bool {
    if !workspace.local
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

fn select_binary(cmd: &mut Command, tool: Tool) {
    cmd.args(["-p", tool.package, "--bin", tool.bin()]);
}

#[derive(Parser)]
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
    target_dir: Option<PathBuf>,
    #[command(flatten)]
    cargo: CargoOptions,
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let mut options = Build::parse_from(args);
    let server_only = options.server_only || options.tools == ["server"];
    let proxy = options.tools.iter().any(|id| id == "loader-dll");
    options.tools.retain(|id| id != "loader-dll");
    if !proxy || !options.tools.is_empty() {
        options.compile(server_only)?;
    }
    if proxy {
        client_bridge::build_proxy(&env::current_dir()?, options.cargo.plan)?;
    }
    Ok(())
}

impl Build {
    fn compile(&self, server_only: bool) -> Result<()> {
        let repo = env::current_dir()?;
        let (mut cmd, rustc_args) =
            build_command(&Workspace::discover(&repo), server_only && !self.release)?;
        if let Some(dir) = &self.target_dir {
            cmd.arg("--target-dir").arg(dir);
        }
        self.cargo.add_offline(&mut cmd);
        if self.production {
            cmd.args(["--locked", "--profile", "production"]);
            for id in PRODUCTION {
                cmd.args(["-p", tool_catalog::required(id).package]);
            }
        } else if server_only {
            select_binary(&mut cmd, tool_catalog::required("server"));
        } else if self.tools.is_empty() {
            cmd.arg("--workspace");
        } else {
            for id in &self.tools {
                ensure!(id != "gui", "请使用 cargo xtask gui --build-only");
                let selected = tool(id).with_context(|| format!("未知构建目标 {id}"))?;
                cmd.args(["-p", selected.package]);
            }
        }
        if self.release {
            cmd.arg("--release");
        }
        let bins = artifacts::build(&mut cmd, self.cargo.plan, rustc_args)?;
        if self.production && !self.cargo.plan {
            for id in PRODUCTION {
                let name = tool_catalog::required(id).bin();
                let path = bins
                    .get(name)
                    .with_context(|| format!("Cargo 未返回 {name} 产物"))?;
                let (size, digest) = version_stamp::digest(path)?;
                println!("{name}  {size} B  {digest}  {}", path.display());
            }
        }
        Ok(())
    }
}

struct Invocation<'a> {
    id: &'a str,
    forwarded: Vec<&'a str>,
    cargo: CargoOptions,
}

impl<'a> Invocation<'a> {
    fn parse(args: &'a [String]) -> Self {
        let mut cargo = CargoOptions::default();
        let mut id = None;
        let mut forwarded = Vec::new();
        let mut iter = args.iter().map(String::as_str);
        // 工具名之后的 --offline 属于工具，-- 之后连 --plan 也原样传递。
        while let Some(arg) = iter.next() {
            match arg {
                "--plan" => cargo.plan = true,
                "--offline" if id.is_none() => cargo.offline = true,
                "--" => {
                    forwarded.extend(iter);
                    break;
                }
                _ if id.is_none() => id = Some(arg),
                _ => forwarded.push(arg),
            }
        }
        Self {
            id: id.unwrap_or("server"),
            forwarded,
            cargo,
        }
    }
}

pub(crate) fn run_tool(args: &[String]) -> Result<()> {
    let Invocation {
        id,
        forwarded,
        cargo,
    } = Invocation::parse(args);
    if id == "gui" {
        return gui::run(cargo, forwarded);
    }
    let selected =
        tool(id).with_context(|| format!("未知工具「{id}」。运行 cargo xtask help 查看用法。"))?;
    let repo = env::current_dir()?;
    let workspace = Workspace::discover(&repo);
    let (mut cmd, rustc_args) = build_command(&workspace, id == "server")?;
    ensure!(selected.runnable(), "{id} 只能构建，不能运行");
    select_binary(&mut cmd, selected);
    cargo.add_offline(&mut cmd);
    let mut bins = artifacts::build(&mut cmd, cargo.plan, rustc_args)?;
    let bin = selected.bin();
    let path = if cargo.plan {
        bin.into()
    } else {
        bins.remove(bin)
            .with_context(|| format!("Cargo 未返回 {bin} 产物"))?
    };
    let mut program = Command::new(path);
    workspace.configure(&mut program)?;
    if id == "server"
        && !forwarded
            .iter()
            .any(|s| *s == "--config" || s.starts_with("--config=") || s.starts_with("-c"))
        && Path::new("config/dtnext.toml").try_exists()?
    {
        program.args(["--config", "config/dtnext.toml"]);
    }
    execute(program.args(forwarded), cargo.plan)
}
