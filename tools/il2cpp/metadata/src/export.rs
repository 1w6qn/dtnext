//! 逐行导出声明目录。HTML 与文本格式共用筛选、排序和行模型。
use crate::{contains_ignore_ascii_case, index_of, members};
use anyhow::{ensure, Context, Result};
use il2cpp_metadata::Metadata;
use serde::Serialize;
use std::{
    io::{BufWriter, Write},
    path::PathBuf,
};

#[derive(clap::Args)]
pub struct Args {
    /// 新文件路径。已有文件须显式指定 --overwrite。
    #[arg(long)]
    pub out: PathBuf,
    /// 缺省根据扩展名识别。
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// 导出记录种类。all 包含所有类型和成员。
    #[arg(long, value_enum, default_value = "type")]
    kind: Kind,
    /// 精确限定镜像名称。
    #[arg(long)]
    image: Option<String>,
    /// 精确限定命名空间。
    #[arg(long)]
    namespace: Option<String>,
    /// 按所属类型全名或成员名筛选。
    #[arg(long)]
    filter: Option<String>,
    /// 限制导出的记录数。
    #[arg(long)]
    limit: Option<usize>,
    /// 在标准错误输出进度及内存用量。
    #[arg(long)]
    progress: bool,
    #[arg(long)]
    overwrite: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Csv,
    Markdown,
    Jsonl,
    Html,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    All,
    Type,
    Field,
    Method,
    Property,
    Event,
    Parameter,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    image: &'a str,
    namespace: &'a str,
    owner: &'a str,
    owner_index: usize,
    kind: Kind,
    name: &'a str,
    token: String,
    detail: String,
}

fn cell(text: &str, csv: bool) -> String {
    if csv {
        // CSV 文件常被直接导入电子表格，用户提供的标识符只作为文本。
        let prefix = if text.trim_start().starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        format!("\"{prefix}{}\"", text.replace('"', "\"\""))
    } else {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace(['\r', '\n'], " ")
    }
}

fn output(w: &mut impl Write, format: Format, row: &Row<'_>, n: usize) -> Result<()> {
    match format {
        Format::Jsonl => {
            serde_json::to_writer(&mut *w, row)?;
            w.write_all(b"\n")?;
        }
        Format::Html => {
            if n > 0 {
                w.write_all(b",\n")?;
            }
            w.write_all(
                serde_json::to_string(row)?
                    .replace('<', "\\u003c")
                    .as_bytes(),
            )?;
        }
        Format::Csv | Format::Markdown => {
            let csv = matches!(format, Format::Csv);
            let kind = serde_json::to_value(row.kind)?;
            let fields = [
                row.image,
                row.namespace,
                row.owner,
                &row.owner_index.to_string(),
                kind.as_str().unwrap_or(""),
                row.name,
                &row.token,
                &row.detail,
            ]
            .map(|s| cell(s, csv));
            if csv {
                write!(w, "{}\r\n", fields.join(","))?;
            } else {
                writeln!(w, "| {} |", fields.join(" | "))?;
            }
        }
    }
    Ok(())
}

pub fn write(md: &Metadata, args: &Args, json: bool) -> Result<()> {
    let format = match args.format {
        Some(f) => f,
        None => match args
            .out
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "csv" => Format::Csv,
            "md" | "markdown" => Format::Markdown,
            "jsonl" => Format::Jsonl,
            "html" | "htm" => Format::Html,
            _ => anyhow::bail!("请指定 --format csv、markdown、jsonl 或 html"),
        },
    };
    let types = members::image_types(md, args.image.as_deref())?;
    let filter = args
        .filter
        .as_ref()
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_default();
    let limit = args.limit.unwrap_or(usize::MAX);
    let (top, bottom) = include_str!("report.html")
        .split_once("@@DATA@@")
        .context("报告模板缺少数据区")?;
    let mut n = 0;
    let mut scanned = 0;
    // 新文件直接独占创建，不要求文件系统支持硬链接。覆盖时先完成同目录临时文件。
    ensure!(
        args.overwrite || !args.out.try_exists()?,
        "输出文件已存在，请换用新路径或指定 --overwrite"
    );
    let temp = if args.overwrite {
        let mut path = args.out.clone().into_os_string();
        path.push(format!(".{}.part", std::process::id()));
        PathBuf::from(path)
    } else {
        args.out.clone()
    };
    let file =
        std::fs::File::create_new(&temp).with_context(|| format!("创建 {}", temp.display()))?;
    let save = (|| -> Result<()> {
        let mut out = BufWriter::with_capacity(1024 * 1024, file);
        match format {
            Format::Csv => out.write_all(b"image,namespace,owner,ownerIndex,kind,name,token,detail\r\n")?,
            Format::Markdown => writeln!(out,
                "| 镜像 | 命名空间 | 类型 | 定义下标 | 种类 | 名称 | Token | 详情 |\n|---|---|---|---:|---|---|---|---|"
            )?,
            Format::Html => {
                out.write_all(top.as_bytes())?;
                out.write_all(b"[")?;
            }
            Format::Jsonl => {}
        }
        for (i, ty) in types.iter().enumerate() {
            if n >= limit {
                break;
            }
            progress(args.progress, i, types.len(), n);
            scanned = i + 1;
            let namespace = md.string(ty.namespace_index)?;
            if args.namespace.as_ref().is_some_and(|ns| ns != namespace) {
                continue;
            }
            let owner_index = index_of(md, ty);
            let image = md
                .image_of_type_index(owner_index)
                .map(|img| md.string(img.name_index))
                .transpose()?
                .unwrap_or("");
            let owner = md.type_full_name(ty);
            let matches = contains_ignore_ascii_case(&owner, &filter);
            macro_rules! emit {
                ($kind:ident,$name:expr,$token:expr,$detail:expr) => {{
                    if n < limit && (args.kind == Kind::All || args.kind == Kind::$kind) {
                        let name = $name;
                        if matches || contains_ignore_ascii_case(name, &filter) {
                            output(
                                &mut out,
                                format,
                                &Row {
                                    owner: &owner,
                                    owner_index,
                                    image,
                                    namespace,
                                    kind: Kind::$kind,
                                    name,
                                    token: format!("{:#010x}", $token),
                                    detail: $detail,
                                },
                                n,
                            )?;
                            n += 1;
                        }
                    }
                }};
            }
            emit!(
                Type,
                md.type_name(ty),
                ty.token,
                format!(
                    "字段 {} · 方法 {} · 属性 {} · 事件 {}",
                    ty.field_count, ty.method_count, ty.property_count, ty.event_count
                )
            );
            for f in md.fields_of(ty) {
                emit!(
                    Field,
                    md.field_name(f),
                    f.token,
                    format!("type#{}", f.type_index)
                );
            }
            for m in md.methods_of(ty) {
                emit!(
                    Method,
                    md.method_name(m),
                    m.token,
                    format!("参数 {} · 返回 type#{}", m.parameter_count, m.return_type)
                );
                if matches!(args.kind, Kind::All | Kind::Parameter) {
                    for (j, p) in md.parameters_of(m).iter().enumerate() {
                        emit!(
                            Parameter,
                            md.parameter_name(p),
                            p.token,
                            format!(
                                "{} ({:#010x}) [{}] type#{}",
                                md.method_name(m),
                                m.token,
                                j,
                                p.type_index
                            )
                        );
                    }
                }
            }
            for p in md.properties_of(ty) {
                emit!(
                    Property,
                    md.property_name(p),
                    p.token,
                    format!("get={} set={}", p.get, p.set)
                );
            }
            for e in md.events_of(ty) {
                emit!(
                    Event,
                    md.event_name(e),
                    e.token,
                    format!("type#{}", e.type_index)
                );
            }
        }
        if matches!(format, Format::Html) {
            out.write_all(b"]")?;
            out.write_all(bottom.as_bytes())?;
        }
        out.flush()?;
        drop(out);
        if args.overwrite {
            std::fs::rename(&temp, &args.out)?;
        }
        Ok(())
    })();
    if save.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    save?;
    if args.progress {
        show_progress(scanned, types.len(), n);
    }
    if json {
        println!("{}", serde_json::json!({"out":args.out,"rows":n}));
    } else {
        println!("已导出 {n} 条至 {}", args.out.display());
    }
    Ok(())
}

pub fn progress(enabled: bool, index: usize, total: usize, rows: usize) {
    if !enabled || (index != total && index % ((total / 20).max(1)) != 0) {
        return;
    }
    show_progress(index, total, rows);
}

fn show_progress(index: usize, total: usize, rows: usize) {
    let rss = memory()
        .map(|bytes| format!("{:.1} MiB", bytes as f64 / 1048576.0))
        .unwrap_or_else(|| "不可用".into());
    eprintln!("类型 {index}/{total} · 已输出 {rows} 条 · 当前进程内存 {rss}");
}

#[cfg(windows)]
fn memory() -> Option<usize> {
    #[repr(C)]
    struct Counters {
        size: u32,
        faults: u32,
        peak: usize,
        current: usize,
        rest: [usize; 6],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
    }
    let size = std::mem::size_of::<Counters>() as u32;
    let mut counters = Counters {
        size,
        faults: 0,
        peak: 0,
        current: 0,
        rest: [0; 6],
    };
    // 只读取当前导出进程自身的工作集，结构与 PROCESS_MEMORY_COUNTERS 对齐。
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (ok != 0).then_some(counters.current)
}

#[cfg(not(windows))]
fn memory() -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse::<usize>()
        .ok()?
        .checked_mul(1024)
}
