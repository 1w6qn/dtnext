use super::Solved;
use crate::{Catalog, Plan};
use anyhow::{Context, Result};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

pub(super) fn write_new(path: &Path, data: &impl Serialize) -> Result<()> {
    publish(path, |out| {
        serde_json::to_writer_pretty(&mut *out, data)?;
        out.write_all(b"\n")?;
        Ok(())
    })
}

pub(super) fn publish(path: &Path, emit: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let file = path
        .file_name()
        .context("缺少输出文件名")?
        .to_str()
        .context("需要 UTF-8 文件名")?;
    let temp = path.with_file_name(format!(".{file}.{}.part", std::process::id()));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> Result<()> {
        emit(&mut out)?;
        out.sync_all()?;
        drop(out);
        // Publish only complete results without racing another run or replacing
        // a file supplied by the player.
        fs::hard_link(&temp, path).context("输出路径已存在或文件系统不支持原子发布")?;
        Ok(())
    })();
    let cleanup = fs::remove_file(&temp);
    result?;
    cleanup?;
    Ok(())
}

pub(super) fn print(v: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, v)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

pub(super) fn report(value: &impl Serialize, path: Option<&Path>) -> Result<()> {
    if let Some(path) = path {
        write_new(path, value)?;
    }
    print(value)
}

pub(super) fn with_catalog_time(mut value: Value, catalog_us: u64) -> Value {
    value["catalog_us"] = json!(catalog_us);
    value
}

pub(super) fn sheet(catalog: &Catalog, plan: &Plan) -> Result<()> {
    let stage = catalog.verify(plan, &Budget::unlimited())?;
    crate::sheet(&stage, plan)
}

pub(super) fn solution(
    catalog: &Catalog,
    solved: Solved,
    path: Option<&Path>,
    show_sheet: bool,
    catalog_us: u64,
) -> Result<()> {
    if let Some(path) = path {
        write_new(path, &solved)?;
    }
    if !show_sheet {
        return print(&with_catalog_time(
            serde_json::to_value(solved)?,
            catalog_us,
        ));
    }
    if let Some(plan) = &solved.plan {
        return sheet(catalog, plan);
    }
    writeln!(
        io::stdout().lock(),
        "{} [{}] · 未得到可复验方案：{}",
        solved.code,
        solved.stop,
        solved
            .hint
            .or(solved.reason.as_deref())
            .unwrap_or("限时内没有完成复验")
    )?;
    Ok(())
}
