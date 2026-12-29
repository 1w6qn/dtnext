mod cli;
mod compare;
mod coverage;
mod diagnostics;
mod dump;
mod export;
mod members;
mod relations;
mod runtime;
mod search;
mod session;
mod stats;
mod summary;
mod types;
mod values;

use cli::{Cli, Command, resolve_metadata_path};
use dump::dump;
use runtime::runtime_command;
use search::{contains_ignore_ascii_case, fields, find_fields, find_returns, methods, strings};
use summary::{exports_command, images, info, registrations, sections};
use types::{display_type, index_of, page_with_total, type_full_name, types};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use il2cpp_metadata::{Metadata, PeFile, RuntimeView, TypeDef};
use std::path::{Path, PathBuf};

/// 官方 PC 客户端的默认元数据路径。
const DEFAULT_METADATA: &str = r"D:\Game\Hypergryph Launcher\games\Arknights\Arknights_Data\il2cpp_data\Metadata\global-metadata.dat";

fn main_inner() -> Result<()> {
    let mut cli = match Cli::try_parse() {
        Ok(opts) => opts,
        Err(e) if !e.use_stderr() => {
            e.print()?;
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    if cli.dll.is_none() && !matches!(cli.command, Command::Runtime { .. }) {
        cli.dll = std::env::var_os("IL2CPP_DLL")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
    }
    match &cli.command {
        Command::Runtime { .. } => return runtime_command(cli),
        Command::Exports { .. } | Command::Api => return exports_command(cli),
        _ => {}
    }
    let path = resolve_metadata_path(cli.metadata.clone())?;
    let output = match &cli.command {
        Command::Export(args) => Some(&args.out),
        Command::Dump { out, .. } => Some(out),
        _ => None,
    };
    if let Some(out) = output.filter(|file| file.exists()) {
        let target = out.canonicalize()?;
        for source in std::iter::once(&path).chain(cli.dll.iter()) {
            if source.canonicalize().is_ok_and(|p| p == target) {
                bail!("输出文件不能与输入文件相同");
            }
        }
    }
    let mut metadata = Metadata::open(&path).with_context(|| format!("解析 {}", path.display()))?;
    if let Some(dir) = &cli.cache_dir {
        let hit = metadata.use_cache(dir)?;
        if matches!(cli.command, Command::Cache) {
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({"hit":hit,"directory":dir,"types":metadata.types().len()})
                );
            } else {
                println!(
                    "{} · {} 个类型 · {}",
                    if hit { "已命中" } else { "已生成" },
                    metadata.types().len(),
                    dir.display()
                );
            }
            return Ok(());
        }
    }
    let pe = std::cell::OnceCell::new();
    let session = session::Session::new(&metadata, cli.dll.as_deref(), &pe);
    run(cli.command, cli.json, &session)
}

fn run(command: Command, json: bool, session: &session::Session<'_>) -> Result<()> {
    let md = session.md;
    match command {
        Command::Cache => bail!("cache 需要 --cache-dir <目录>"),
        Command::Diagnose { limit, offset } => diagnostics::report(md, limit, offset, json),
        Command::Batch { input } => session::batch(session, input.as_deref(), json),
        Command::Shell => session::shell(session, json),
        Command::Export(args) => export::write(md, &args, json),
        Command::Diff(args) => compare::report(md, session.view()?, &args, false, json),
        Command::Generics(args) => {
            relations::report(md, session.view()?, &args, relations::Kind::Generics, json)
        }
        Command::Inheritance(args) => relations::report(
            md,
            session.view()?,
            &args,
            relations::Kind::Inheritance,
            json,
        ),
        Command::Interfaces(args) => relations::report(
            md,
            session.view()?,
            &args,
            relations::Kind::Interfaces,
            json,
        ),
        Command::Nested(args) => {
            relations::report(md, session.view()?, &args, relations::Kind::Nested, json)
        }
        Command::References(args) => relations::report(
            md,
            session.view()?,
            &args,
            relations::Kind::References,
            json,
        ),
        Command::Enums(args) => {
            values::report(md, session.view()?, &args, values::Kind::Enums, json)
        }
        Command::Signature(args) => compare::signature(md, session.view()?, &args, json),
        Command::Attributes(args) => {
            values::report(md, session.view()?, &args, values::Kind::Attributes, json)
        }
        Command::Defaults(args) => {
            values::report(md, session.view()?, &args, values::Kind::Defaults, json)
        }
        Command::Dependencies(args) => relations::report(
            md,
            session.view()?,
            &args,
            relations::Kind::Dependencies,
            json,
        ),
        Command::SchemaDiff(args) => compare::report(md, session.view()?, &args, true, json),
        Command::Info => info(md, json),
        Command::Coverage { baseline, profile } => coverage::report(
            md,
            session.view()?.context("coverage 需要 --dll")?,
            json,
            baseline.as_deref(),
            profile.as_deref(),
        ),
        Command::Registrations => registrations(session, json),
        Command::Sections => sections(md, json),
        Command::Images => images(md, json),
        Command::Stats(args) => stats::report(md, &args, json),
        Command::Types {
            image,
            namespace,
            filter,
            limit,
            offset,
        } => types(
            md,
            members::image_types(md, image.as_deref())?,
            namespace.as_deref(),
            filter.as_deref(),
            limit,
            offset,
            json,
        ),
        Command::Type { name, index, image } => {
            let ty = members::select_type(md, image.as_deref(), name.as_deref(), index)?;
            display_type(md, ty, json, session.view()?)
        }
        Command::Methods(args) => methods(md, &args, json),
        Command::Fields(args) => fields(md, &args, json),
        Command::Properties(args) => {
            members::list(md, &args, members::Kind::Properties, json, session.view()?)
        }
        Command::Events(args) => {
            members::list(md, &args, members::Kind::Events, json, session.view()?)
        }
        Command::Parameters { query, method } => members::list(
            md,
            &query,
            members::Kind::Parameters(method.as_deref()),
            json,
            session.view()?,
        ),
        Command::FindFields { query, contains } => {
            find_fields(md, &query, &contains, json, session.view()?)
        }
        Command::FindReturns { query, contains } => {
            find_returns(md, &query, &contains, json, session.view()?)
        }
        Command::Strings {
            filter,
            limit,
            offset,
        } => strings(md, filter.as_deref(), limit, offset, json),
        Command::Dump {
            out,
            limit,
            progress,
        } => {
            dump(md, &out, limit, session.view()?, progress)?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({"out":out, "exportedTypes":limit.unwrap_or(usize::MAX).min(md.types().len())})
                );
            }
            Ok(())
        }
        Command::Exports { .. } => unreachable!("Exports 在 main 里提前处理"),
        Command::Api => unreachable!("Api 在 main 里提前处理"),
        Command::Runtime { .. } => unreachable!("Runtime 在 main 里提前处理"),
    }
}

fn main() -> std::process::ExitCode {
    let machine = std::env::args_os().any(|arg| arg == "--json");
    let mut failed = false;
    let status = dtnext_log::cli("il2cpp-metadata", || -> Result<()> {
        match main_inner() {
            Err(err) if machine => {
                eprintln!("{}", diagnostics::error(&err));
                failed = true;
                Ok(())
            }
            result => result,
        }
    });
    if failed {
        std::process::ExitCode::FAILURE
    } else {
        status
    }
}
