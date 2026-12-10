//! 从按业务域维护的端点清单生成 Rust 契约。

mod contract;

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Parser;
use contract::Contracts;

#[derive(Debug, Parser)]
#[command(name = "contract-gen", about = "DoctorateNext contract generator")]
struct Args {
    #[arg(long, default_value = "contracts/endpoints.json")]
    manifest: PathBuf,
    #[arg(long, default_value = "crates/dtnext-contract/src/generated.rs")]
    out: PathBuf,
    /// 客户端 ServiceCode 面清单：用于路径校验与覆盖率报告。
    #[arg(long, default_value = "contracts/service-codes.json")]
    surface: PathBuf,
    /// 客户端路径 -> 请求/响应类映射（type-map-gen 生成）：用于类型名校验。
    #[arg(long, default_value = "contracts/type-map.json")]
    type_map: PathBuf,
    /// 统一错误响应清单（code -> HTTP status + body）：生成 dtnext_contract::errors。
    #[arg(long, default_value = "contracts/errors.json")]
    errors: PathBuf,
    /// 业务 result 码清单（HTTP 200 + 固定 {"result":N} 响应体）：生成 dtnext_contract::results。
    #[arg(long, default_value = "contracts/results.json")]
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

fn main_inner() -> Result<()> {
    let args = Args::parse();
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

    let rendered = contracts.render();
    if args.check {
        if std::fs::read_to_string(&args.out).unwrap_or_default() != rendered {
            bail!(
                "generated file is stale: {} (run without --check to regenerate)",
                args.out.display()
            );
        }
        println!("contract-gen: up to date ({})", contracts.summary());
    } else {
        if let Some(parent) = args.out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&args.out, rendered)?;
        println!(
            "contract-gen: wrote {} ({})",
            args.out.display(),
            contracts.summary()
        );
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("contract-gen", main_inner)
}
