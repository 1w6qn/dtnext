mod artifacts;
mod build;
mod check;
mod client;
mod command;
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

use anyhow::{Context, Result};
use command::{CargoOptions, cargo, git, git_head, scratch_dir};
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
  player timeline <uid> [--operation 操作]  从新到旧查看玩家提交
  player event <uid> <seq>                查看单次提交的来源、规则、奖励和变更
  explain [操作] [--uid UID]              解释最近一条匹配的提交，例如 battleFinish
  timeline 和 explain 可组合 --item ID、--source 来源、--path /status/gold 筛选。
  player diff <uid> --from N --to M [--path 路径]  查看序号区间 (N, M] 的净变化
  player field <uid> /status/gold --at N  用绝对 JSON Pointer 查看序号 N 提交后的字段
  player partition <uid> <key> --at N     查看序号 N 提交后的分区
  以上玩家查询连接本地管理面，支持 --addr、--token-file、--json 和 --help。
  scaffold <endpoint|activity> <目标>      预览接入骨架，--out 新目录 分文件输出
  check [--plan] [--offline] [--dependents] [目标 ...]  按改动或指定目标检查，可追加一层直接依赖方
  build [工具... | --server-only] [--release]  构建主工作区，另支持 --production
  run [--offline] [工具] [参数 ...]       默认 server，工具名也可直接作为子命令
  gui [--check | --build-only]           构建或打开桌面窗口
  checkin <tasks|run|web|start|status|stop>  外部账号自动化，--help 查看目录、账号和任务参数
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
            .filter(|t| t.runnable())
            .map(|t| t.id)
            .collect::<Vec<_>>()
            .join(", ")
    );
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
    let mut args: Vec<_> = env::args().skip(1).collect();
    let Some((task, rest)) = args.split_first() else {
        help();
        return Ok(());
    };
    match task.as_str() {
        "help" | "--help" | "-h" => {
            help();
            Ok(())
        }
        "build" => build::run(rest),
        "context" | "locate" | "examples" | "impact" | "state" | "coupling" | "hotspots" => {
            navigation::run(&args)
        }
        "player" | "explain" => {
            args.insert(0, "admin".into());
            build::run_tool(&args)
        }
        "scaffold" => scaffold::run(rest),
        "check" => check::run(rest),
        "client-bridge" => client::bridge::run(rest),
        "client-restore" => client::restore::run(rest),
        "contract" => command::contract(rest),
        "gui" => gui::run(CargoOptions::default(), rest.iter().map(String::as_str)),
        "checkin" => execute(Command::new("node").arg("tools/checkin/main.cjs").args(rest), false),
        "bench-multi" => maintenance::bench_multi(rest),
        "autochess-schema" => maintenance::autochess_schema(rest),
        "release" => release::run(rest),
        "client-plugins" => gui::client_plugins(rest),
        "client-test" => execute(Command::new("python").arg("scripts/client/cli.py").args(rest), false),
        "run" => build::run_tool(rest),
        _ => build::run_tool(&args),
    }
}
