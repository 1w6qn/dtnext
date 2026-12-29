mod type_map;

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use contract_gen::Contracts;

const OUTPUT: &str = "protocol/contract/src/generated.rs";
const MANIFEST: &str = "protocol/endpoints.json";
const SERVICE_CODES: &str = "protocol/service-codes.json";
const TYPE_MAP: &str = "protocol/type-map.json";
const RESPONSE_CODES: &str = "protocol/response-codes.json";

#[derive(Debug, Parser)]
#[command(
    name = "contract-gen",
    about = "DoctorateNext contract generator",
    args_conflicts_with_subcommands = true
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    #[arg(long, default_value = MANIFEST)]
    manifest: PathBuf,
    /// 默认更新仓库入口与校验摘要。指定其他输出路径时导出完整 Rust 源码。
    #[arg(long, default_value = OUTPUT)]
    out: PathBuf,
    /// 客户端 ServiceCode 面清单：用于路径校验与覆盖率报告。
    #[arg(long, default_value = SERVICE_CODES)]
    surface: PathBuf,
    /// 客户端路径 -> 请求/响应类映射（由 type-map 子命令生成），用于类型名校验。
    #[arg(long, default_value = TYPE_MAP)]
    type_map: PathBuf,
    /// 统一错误响应清单（code -> HTTP status + body）：生成 dtnext_contract::errors。
    #[arg(long, default_value = RESPONSE_CODES)]
    errors: PathBuf,
    /// 业务 result 码清单（HTTP 200 + 固定 {"result":N} 响应体）：生成 dtnext_contract::results。
    #[arg(long, default_value = RESPONSE_CODES)]
    results: PathBuf,
    /// 只校验输出是否与生成结果一致（不一致退出码 1）
    #[arg(long)]
    check: bool,
    /// 打印按域覆盖率报告后退出（不写文件）。
    #[arg(long)]
    report: bool,
    /// 输出当前实现的端点索引 JSON；不包含历史客户端验收结论。
    #[arg(long, conflicts_with_all = ["check", "report"])]
    route_index: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 从反编译客户端提取服务路径对应的请求和响应类型。
    TypeMap(type_map::Args),
}

fn main_inner() -> Result<()> {
    let args = Args::parse();
    if let Some(Command::TypeMap(options)) = args.command {
        return type_map::run(options);
    }

    let contracts = Contracts::load(
        &args.manifest,
        &args.surface,
        &args.type_map,
        &args.errors,
        &args.results,
    )?;
    if args.route_index {
        contracts.write_route_index(std::io::stdout().lock())?;
        return Ok(());
    }
    if args.report {
        contracts.print_report();
        return Ok(());
    }

    let source = if args.out == Path::new(OUTPUT)
        && args.manifest == Path::new(MANIFEST)
        && args.surface == Path::new(SERVICE_CODES)
        && args.type_map == Path::new(TYPE_MAP)
        && args.errors == Path::new(RESPONSE_CODES)
        && args.results == Path::new(RESPONSE_CODES)
    {
        contracts.entry()
    } else {
        contracts.render()
    };
    write_or_check(&args.out, &source, args.check)?;
    if args.check {
        println!("contract-gen: up to date ({})", contracts.summary());
    } else {
        println!(
            "contract-gen: wrote {} ({})",
            args.out.display(),
            contracts.summary()
        );
    }
    Ok(())
}

fn write_or_check(out: &Path, rendered: &str, check: bool) -> Result<()> {
    if check {
        // Git 在 Windows 检出时可能将生成器的 LF 转为 CRLF。
        let existing = std::fs::read_to_string(out).unwrap_or_default();
        if existing != rendered && existing.replace("\r\n", "\n") != rendered {
            bail!(
                "generated file is stale: {} (run without --check to regenerate)",
                out.display()
            );
        }
    } else {
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out, rendered)?;
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("contract-gen", main_inner)
}
