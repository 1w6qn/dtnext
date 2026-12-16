//! `il2cpp-metadata` 命令行工具。
//!
//! 用途是在**不启动游戏**的前提下检查 `global-metadata.dat`：确认版本与区段、列出
//! 镜像/程序集、按名字或子串查类型、展开某个类型的字段/方法/属性/事件，以及把
//! 指定范围导出成 JSON 供后续运行时桥使用。

mod compare;
mod coverage;
mod diagnostics;
mod export;
mod members;
mod relations;
mod session;
mod stats;
mod values;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use il2cpp_metadata::{Metadata, PeFile, RuntimeView, TypeDef};
use std::path::{Path, PathBuf};

/// 官方 PC 客户端的默认元数据路径。
const DEFAULT_METADATA: &str = r"D:\Game\Hypergryph Launcher\games\Arknights\Arknights_Data\il2cpp_data\Metadata\global-metadata.dat";

#[derive(Parser)]
#[command(
    name = "il2cpp-metadata",
    version,
    about = "解析并查询 Unity IL2CPP global-metadata.dat（支持元数据版本 29 和 31）"
)]
struct Cli {
    /// global-metadata.dat 路径；缺省依次取该参数、`IL2CPP_METADATA` 环境变量、官方客户端默认路径。
    #[arg(long, global = true)]
    metadata: Option<PathBuf>,

    /// 以 JSON 输出（适合管道处理）。
    #[arg(long, global = true)]
    json: bool,

    /// `GameAssembly.dll` 路径；提供后会额外解析字段偏移与字段/参数类型。
    #[arg(long, global = true)]
    dll: Option<PathBuf>,

    /// 持久化全名索引目录。默认仅使用进程内索引。
    #[arg(long, global = true)]
    cache_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 打印总览（版本、区段数、各类记录数量）。
    Info,
    /// 在 GameAssembly.dll 里定位 Il2CppMetadataRegistration 并打印表信息。
    Registrations,
    /// 核对各镜像、类型、字段与方法的离线绑定覆盖率及缺失原因。
    Coverage {
        /// 同版元数据的历史 coverage JSON，按指标和镜像名对照。
        #[arg(long)]
        baseline: Option<PathBuf>,
        /// 核对指定的公开数据成员清单。
        #[arg(long)]
        profile: Option<PathBuf>,
    },
    /// 比较两份元数据中的类型与成员声明。
    Diff(compare::Args),
    /// 查询泛型类型、方法、参数及约束。
    Generics(relations::Args),
    /// 展开父类链及派生类型。
    Inheritance(relations::Args),
    /// 查看接口声明和实现关系。
    Interfaces(relations::Args),
    /// 查看嵌套类型与外部类型。
    Nested(relations::Args),
    /// 查找成员声明中引用该类型的位置。
    References(relations::Args),
    /// 查看枚举成员和常量值。
    Enums(values::Args),
    /// 按方法签名和有序参数精确筛选重载。
    Signature(compare::SignatureArgs),
    /// 列出自定义特性的声明与构造器。
    Attributes(values::Args),
    /// 查看字段及参数默认值。
    Defaults(values::Args),
    /// 查看程序集引用和反向依赖。
    Dependencies(relations::Args),
    /// 对比数据模型的字段、属性及兼容性变化。
    SchemaDiff(compare::Args),
    /// 构建或核对全名索引，需 --cache-dir。
    Cache,
    /// 按区段和记录下标定位数据完整性问题。
    Diagnose {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// 导出类型与成员目录（CSV、Markdown、JSONL 或独立 HTML）。
    Export(export::Args),
    /// 复用同一份元数据执行只读查询。每行一条命令或 JSON 参数数组。
    Batch {
        /// 命令文件，省略时读取标准输入。
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// 交互式离线查询，支持补全、history 和 !编号。
    Shell,
    /// 列出头部的 31 个区段及其偏移/大小。
    Sections,
    /// 列出镜像与所属程序集。
    Images,
    /// 汇总镜像或命名空间中的类型与成员数量。
    Stats(stats::Args),
    /// 列出类型定义。
    Types {
        /// 只列出指定镜像中的类型（含 .dll 后缀）。
        #[arg(long)]
        image: Option<String>,
        /// 只保留该命名空间下的类型（精确匹配）。
        #[arg(long)]
        namespace: Option<String>,
        /// 按全名子串过滤（大小写不敏感）。
        #[arg(long)]
        filter: Option<String>,
        /// 最多输出条数。
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// 跳过前 N 条。
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// 按全名或定义下标展开单个类型。
    Type {
        /// 类型全名，无命名空间时只写名称。
        #[arg(required_unless_present = "index", conflicts_with = "index")]
        name: Option<String>,
        /// types 输出中的全局类型定义下标。
        #[arg(long)]
        index: Option<usize>,
        /// 精确匹配镜像名（含 .dll 后缀）。
        #[arg(long)]
        image: Option<String>,
    },
    /// 列出方法定义。
    Methods(members::Query),
    /// 列出字段定义。
    Fields(members::Query),
    /// 查询属性的读写访问器和声明类型。
    Properties(members::TypedQuery),
    /// 查询事件及其订阅、移除和触发方法。
    Events(members::TypedQuery),
    /// 按名称、方法或数据类型查询方法参数。
    Parameters {
        #[command(flatten)]
        query: members::TypedQuery,
        /// 精确匹配方法名，保留所有同名重载。
        #[arg(long)]
        method: Option<String>,
    },
    /// 按解析后的字段类型名搜索字段（需要 --dll）。
    FindFields {
        #[command(flatten)]
        query: members::Query,
        /// 字段类型名子串，忽略 ASCII 大小写。
        #[arg(long)]
        contains: String,
    },
    /// 按解析后的返回类型名搜索方法（需要 --dll）。
    FindReturns {
        #[command(flatten)]
        query: members::Query,
        /// 返回类型名子串，忽略 ASCII 大小写。
        #[arg(long)]
        contains: String,
    },
    /// 搜索字符串池。
    Strings {
        /// 按子串过滤（大小写不敏感）。
        #[arg(long)]
        filter: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// 把类型表（含成员）导出成 JSON。
    Dump {
        /// 输出文件路径。
        #[arg(long)]
        out: PathBuf,
        /// 最多导出多少个类型（缺省全部）。
        #[arg(long)]
        limit: Option<usize>,
        /// 在标准错误输出进度和当前进程内存用量。
        #[arg(long)]
        progress: bool,
    },
    /// 列出 `GameAssembly.dll` 的导出表（`il2cpp_*` C API 从这里取地址）。
    Exports {
        /// 按导出名子串过滤（大小写不敏感）。
        #[arg(long)]
        filter: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// 检查进程内桥要用的 `il2cpp_*` C API 在 DLL 里是否都有导出。
    Api,
    /// 运行时（进程外）：列模块 / 按 RVA 读内存 / 按字段偏移读写目标进程。
    Runtime {
        /// 目标进程 PID。
        #[arg(long)]
        pid: u32,
        /// 模块名（缺省 `GameAssembly.dll`）。
        #[arg(long)]
        module: Option<String>,
        /// 模块内 RVA（十六进制，可带 0x）。
        #[arg(long)]
        rva: Option<String>,
        /// 绝对地址（十六进制，可带 0x；与 --rva 二选一）。
        #[arg(long)]
        address: Option<String>,
        /// 读/写多少字节（缺省 64）。
        #[arg(long, default_value_t = 64)]
        len: usize,
        /// 申请写权限（只读读取时不用开）。
        #[arg(long)]
        writable: bool,
        /// 要写入的十六进制字节（如 `0a0b0c`）；给了就执行写。
        #[arg(long)]
        write: Option<String>,
        /// 对象地址（十六进制）；配合 --field-class/--field 读/写字段。
        #[arg(long)]
        object: Option<String>,
        /// 字段所属类型全名（需要 --dll 才能算字段偏移）。
        #[arg(long)]
        field_class: Option<String>,
        /// 字段名。
        #[arg(long)]
        field: Option<String>,
    },
}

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

fn resolve_metadata_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path);
    }
    if let Ok(from_env) = std::env::var("IL2CPP_METADATA") {
        if !from_env.is_empty() {
            return Ok(PathBuf::from(from_env));
        }
    }
    let fallback = PathBuf::from(DEFAULT_METADATA);
    if fallback.is_file() {
        return Ok(fallback);
    }
    bail!(
        "没有指定 --metadata，且默认路径不存在：{}\n可以用 --metadata <path> 或设置 IL2CPP_METADATA 环境变量",
        fallback.display()
    )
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

#[cfg(windows)]
fn parse_hex(text: &str) -> Result<u64> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u64::from_str_radix(body, 16).with_context(|| format!("不是合法的十六进制数：{trimmed}"))
}

#[cfg(windows)]
fn parse_hex_bytes(text: &str) -> Result<Vec<u8>> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();
    if cleaned.len() % 2 != 0 {
        bail!("十六进制字节串长度必须是偶数：{text}");
    }
    let mut bytes = Vec::with_capacity(cleaned.len() / 2);
    for i in (0..cleaned.len()).step_by(2) {
        bytes.push(
            u8::from_str_radix(&cleaned[i..i + 2], 16)
                .with_context(|| format!("不是合法的十六进制字节：{}", &cleaned[i..i + 2]))?,
        );
    }
    Ok(bytes)
}

#[cfg(windows)]
fn hexdump(bytes: &[u8], address: u64) -> String {
    let mut out = String::new();
    for (row, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:016x}  ", address + (row * 16) as u64));
        for (col, byte) in chunk.iter().enumerate() {
            if col == 8 {
                out.push(' ');
            }
            out.push_str(&format!("{byte:02x} "));
        }
        for col in chunk.len()..16 {
            if col == 8 {
                out.push(' ');
            }
            out.push_str("   ");
        }
        out.push(' ');
        for byte in chunk {
            out.push(if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            });
        }
        out.push('\n');
    }
    out
}

/// 进程内桥要用的 il2cpp C API（名字, 用途）；缺失任何一项都意味着注入后无法工作。
const IL2CPP_API: &[(&str, &str)] = &[
    ("il2cpp_domain_get", "取当前 AppDomain"),
    ("il2cpp_domain_assembly_open", "按名字打开程序集"),
    ("il2cpp_assembly_get_image", "程序集 → 镜像"),
    ("il2cpp_image_get_name", "镜像名"),
    ("il2cpp_image_get_class_count", "镜像类型数"),
    ("il2cpp_image_get_class", "镜像按下标取类型"),
    (
        "il2cpp_class_from_name",
        "镜像 + 命名空间 + 名字 → Il2CppClass*",
    ),
    ("il2cpp_class_get_name", "类型名"),
    ("il2cpp_class_get_namespace", "命名空间"),
    ("il2cpp_class_get_type", "Il2CppClass* → Il2CppType*"),
    (
        "il2cpp_class_from_type",
        "Il2CppType* → Il2CppClass*（引用与值类型都适用）",
    ),
    (
        "il2cpp_class_value_size",
        "值类型实例大小（结构体按块读写时用）",
    ),
    (
        "il2cpp_class_is_valuetype",
        "类是否为值类型（区分泛型实例是引用还是结构）",
    ),
    ("il2cpp_class_get_field_from_name", "按名字取字段"),
    ("il2cpp_class_get_fields", "枚举字段"),
    ("il2cpp_class_get_method_from_name", "按名字取方法"),
    ("il2cpp_class_get_methods", "枚举方法"),
    ("il2cpp_field_get_offset", "字段偏移"),
    ("il2cpp_field_get_name", "字段名"),
    ("il2cpp_field_get_type", "字段类型"),
    ("il2cpp_field_get_value", "读实例字段"),
    ("il2cpp_field_set_value", "写实例字段"),
    ("il2cpp_field_static_get_value", "读静态字段"),
    ("il2cpp_field_static_set_value", "写静态字段"),
    ("il2cpp_runtime_invoke", "调用托管方法"),
    ("il2cpp_thread_attach", "把线程挂到 IL2CPP 域"),
    ("il2cpp_string_new", "创建 System.String"),
    ("il2cpp_string_chars", "取字符串内容"),
    ("il2cpp_object_new", "按类型创建对象"),
    (
        "il2cpp_object_unbox",
        "装箱对象 → 值数据指针（解值类型返回值用）",
    ),
    ("il2cpp_array_new", "创建数组"),
    ("il2cpp_type_get_name", "类型名字符串"),
    ("il2cpp_method_get_param_count", "参数个数"),
    (
        "il2cpp_method_get_return_type",
        "返回值类型（进程内桥用它区分引用/值类型返回）",
    ),
    ("il2cpp_method_get_param", "参数类型"),
];

/// `exports` / `api` 子命令：只看 DLL，不需要 metadata。
fn exports_command(cli: Cli) -> Result<()> {
    let dll = cli
        .dll
        .clone()
        .context("exports / api 需要 --dll <GameAssembly.dll>")?;
    let pe = PeFile::open(&dll).with_context(|| format!("解析 {}", dll.display()))?;
    let exports = pe
        .exports()
        .with_context(|| format!("读取 {} 导出表", dll.display()))?;

    match &cli.command {
        Command::Exports {
            filter,
            limit,
            offset,
        } => {
            let needle = filter.as_deref().map(str::to_ascii_lowercase);
            let matched: Vec<_> = exports
                .iter()
                .filter(|e| {
                    needle.as_ref().is_none_or(|n| {
                        e.name.to_ascii_lowercase().contains(n)
                            || e.forwarder
                                .as_deref()
                                .is_some_and(|f| f.to_ascii_lowercase().contains(n))
                    })
                })
                .collect();
            if cli.json {
                let page: Vec<_> = matched.iter().skip(*offset).take(*limit).collect();
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                let named = exports.iter().filter(|e| !e.name.is_empty()).count();
                println!(
                    "{}：{} 个导出（{} 个有名字），过滤后 {} 个",
                    dll.display(),
                    exports.len(),
                    named,
                    matched.len()
                );
                for export in matched.iter().skip(*offset).take(*limit) {
                    let forwarder = export
                        .forwarder
                        .as_deref()
                        .map(|f| format!(" -> {f}"))
                        .unwrap_or_default();
                    println!(
                        "#{:<5} rva {:#010x}  {}{}",
                        export.ordinal, export.rva, export.name, forwarder
                    );
                }
            }
        }
        Command::Api => {
            let mut missing = Vec::new();
            let mut items = Vec::new();
            for (name, purpose) in IL2CPP_API {
                let rva = exports.iter().find(|e| e.name == *name).map(|e| e.rva);
                if rva.is_none() {
                    missing.push(*name);
                }
                if cli.json {
                    items.push(serde_json::json!({"name":name, "purpose":purpose, "rva":rva}));
                } else if let Some(rva) = rva {
                    println!("ok    {name:<34} rva {rva:#010x}  {purpose}");
                } else {
                    println!("缺失  {name:<34}                {purpose}");
                }
            }
            let total = IL2CPP_API.len();
            let resolved = total - missing.len();
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({"total":total, "resolved":resolved, "missing":missing, "items":items})
                );
            } else {
                println!("\n{resolved}/{total} 个 API 可解析");
            }
            if !missing.is_empty() {
                bail!("缺少 {} 个 API：{}", missing.len(), missing.join(", "));
            }
        }
        _ => unreachable!("只在 Exports / Api 时调用"),
    }
    Ok(())
}

/// 运行时子命令：进程外读写目标进程内存。
#[cfg(windows)]
fn runtime_command(cli: Cli) -> Result<()> {
    let Command::Runtime {
        pid,
        module,
        rva,
        address,
        len,
        writable,
        write,
        object,
        field_class,
        field,
    } = &cli.command
    else {
        unreachable!("只在 Runtime 时调用");
    };
    if cli.json {
        bail!("runtime 仅提供文本输出，--json 适用于离线命令");
    }
    let writable = *writable || write.is_some();
    let process = il2cpp_metadata::ProcessMemory::open(*pid, writable)
        .with_context(|| format!("打开进程 {pid}"))?;

    let module_name = module.as_deref().unwrap_or("GameAssembly.dll").to_string();
    let resolve_module =
        |process: &il2cpp_metadata::ProcessMemory| -> Result<il2cpp_metadata::ProcessModule> {
            process
                .module_like(&module_name)
                .with_context(|| format!("进程 {pid} 里找不到模块 {module_name}"))
                .cloned()
        };

    // 模式 1：按字段名读写。需要 --dll 才能把字段偏移算出来。
    if let (Some(class), Some(field_name), Some(object)) =
        (field_class.as_deref(), field.as_deref(), object.as_deref())
    {
        let object = parse_hex(object)?;
        let dll = cli
            .dll
            .clone()
            .context("按字段读写需要 --dll <GameAssembly.dll> 来计算字段偏移")?;
        let metadata_path = resolve_metadata_path(cli.metadata.clone())?;
        let metadata = Metadata::open(&metadata_path)?;
        let pe = PeFile::open(&dll)?;
        let view = RuntimeView::open(&pe, &metadata)?;
        let ty = metadata
            .find_type(class)
            .with_context(|| format!("找不到类型 {class}"))?;
        let type_index = metadata
            .types()
            .iter()
            .position(|t| std::ptr::eq(t, ty))
            .context("类型下标")?;
        let field_index = metadata
            .fields_of(ty)
            .iter()
            .position(|f| metadata.field_name(f) == field_name)
            .with_context(|| format!("{class} 里没有字段 {field_name}"))?;
        let offset = view
            .field_offset(type_index, field_index)
            .with_context(|| format!("{class}::{field_name} 没有字段偏移"))?;

        if let Some(bytes) = write {
            let bytes = parse_hex_bytes(bytes)?;
            let written = process.write_field(object, offset, &bytes)?;
            println!(
                "写入 {class}::{field_name} @ object+{offset:#x}（{written} 字节）：{}",
                hexdump(&bytes, object + offset as u64).trim_end()
            );
            return Ok(());
        }

        let size = (*len).max(1);
        let bytes = process.read_field(object, offset, size)?;
        let owner_module = resolve_module(&process)?;
        println!(
            "{class}::{field_name}  object={object:#x}  offset={offset:#x}  module={} base={:#x}",
            owner_module.name, owner_module.base
        );
        if size == 4 {
            println!(
                "u32={}  i32={}  hex={:#010x}",
                u32::from_le_bytes(bytes[..4].try_into()?),
                i32::from_le_bytes(bytes[..4].try_into()?),
                u32::from_le_bytes(bytes[..4].try_into()?)
            );
        } else if size == 8 {
            let value = u64::from_le_bytes(bytes[..8].try_into()?);
            println!("u64={value}  hex={value:#018x}");
        }
        print!("{}", hexdump(&bytes, object + offset as u64));
        return Ok(());
    }

    // 模式 2：绝对地址或模块 RVA。
    let target = match (address.as_deref(), rva.as_deref()) {
        (Some(address), _) => parse_hex(address)?,
        (None, Some(rva)) => resolve_module(&process)?.base + parse_hex(rva)?,
        (None, None) => {
            println!("进程 {pid} 的模块（{} 个）：", process.modules().len());
            for m in process.modules() {
                println!("  {:#018x}  {:#010x}  {}", m.base, m.size, m.name);
            }
            return Ok(());
        }
    };

    if let Some(bytes) = write {
        let bytes = parse_hex_bytes(bytes)?;
        let written = process.write_at(target, &bytes)?;
        println!("写入 {written} 字节到 {target:#x}");
    }
    let bytes = process.read_at(target, *len)?;
    println!("目标 {target:#x}（pid {pid}）");
    print!("{}", hexdump(&bytes, target));
    Ok(())
}

#[cfg(not(windows))]
fn runtime_command(_cli: Cli) -> Result<()> {
    bail!("runtime requires Windows; offline metadata and PE commands remain available")
}

fn registrations(session: &session::Session<'_>, json: bool) -> Result<()> {
    let dll = session
        .dll
        .context("registrations 需要 --dll <GameAssembly.dll>")?;
    let view = session.view()?.context("缺少 DLL")?;
    let pe = view.pe();
    let reg = view.registration();

    if json {
        let mut data = serde_json::to_value(&reg)?;
        data["codeRegistration"] = serde_json::to_value(view.code_registration())?;
        data["modules"] = serde_json::to_value(view.modules())?;
        data["moduleIssues"] = serde_json::to_value(view.module_issues())?;
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }

    println!("dll              {}", dll.display());
    println!("image base       {:#x}", pe.image_base());
    println!("pointer size     {}", pe.pointer_size());
    println!(
        "registration     file+{:#x}  rva {:#x}",
        reg.file_offset, reg.rva
    );
    println!();
    println!("typesCount       {}", reg.types_count);
    println!(
        "types            {:#x}（{}）",
        reg.types_rva,
        if reg.types_are_pointers {
            "指针数组"
        } else {
            "内联结构"
        }
    );
    println!("fieldOffsetsCount {}", reg.field_offsets_count);
    println!("fieldOffsets     {:#x}", reg.field_offsets_rva);
    println!("typeDefSizesCount {}", reg.type_definition_sizes_count);
    println!("typeDefSizes     {:#x}", reg.type_definition_sizes_rva);
    println!(
        "genericClasses   {} @ {:#x?}",
        reg.generic_classes_count, reg.generic_classes_rva
    );
    println!(
        "genericInsts     {} @ {:#x?}",
        reg.generic_insts_count, reg.generic_insts_rva
    );
    println!(
        "genericMethods   {} @ {:#x?}",
        reg.generic_method_table_count, reg.generic_method_table_rva
    );
    println!(
        "methodSpecs      {} @ {:#x?}",
        reg.method_specs_count, reg.method_specs_rva
    );
    println!(
        "metadataUsages   {} @ {:#x?}",
        reg.metadata_usages_count, reg.metadata_usages_rva
    );

    match view.code_registration() {
        Some(code) => {
            println!();
            println!(
                "codeRegistration  file+{:#x}  rva {:#x}",
                code.file_offset, code.rva
            );
            println!("codeGenModulesCount {}", code.code_gen_modules_count);
            println!("codeGenModules    {:#x}", code.code_gen_modules_rva);
            println!(
                "invokerPointers   {} @ {:#x}",
                code.invoker_pointers_count, code.invoker_pointers_rva
            );
            println!("reversePInvoke    {}", code.reverse_pinvoke_wrapper_count);
            println!("genericMethodPtrs {}", code.generic_method_pointers_count);
            println!("interopData       {}", code.interop_data_count);
            println!("modules           {}", view.modules().len());
            for issue in view.module_issues() {
                println!("  slot {}: {}", issue.slot, issue.reason);
            }
            for module in view.modules() {
                println!(
                    "  [{:2}] {:<42} slot={} image={:?} methods={:<6} rva={:#x}",
                    module.index,
                    module.name,
                    module.slot,
                    module.image_index,
                    module.method_pointer_count,
                    module.rva
                );
            }
        }
        None => println!("codeRegistration  未找到"),
    }
    Ok(())
}

fn info(md: &Metadata, json: bool) -> Result<()> {
    let summary = md.summary();
    if json {
        let mut data = serde_json::to_value(&summary)?;
        data["validationIssues"] = serde_json::to_value(md.validate())?;
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }
    println!("version          {}", summary.version);
    println!("file size        {} bytes", summary.file_size);
    println!("header size      {} bytes", summary.header_size);
    println!("sections         {}", md.sections().len());
    println!("images           {}", summary.images);
    println!("assemblies       {}", summary.assemblies);
    println!("types            {}", summary.types);
    println!("methods          {}", summary.methods);
    println!("fields           {}", summary.fields);
    println!("parameters       {}", summary.parameters);
    println!("properties       {}", summary.properties);
    println!("events           {}", summary.events);
    println!("generic containers {}", summary.generic_containers);
    println!("generic parameters {}", summary.generic_parameters);
    println!("string pool      {} bytes", summary.string_pool_bytes);
    let issues = md.validate();
    if issues.is_empty() {
        println!("validate         ok");
    } else {
        println!("validate         {} 个问题", issues.len());
        for issue in issues {
            println!("  - {issue}");
        }
    }
    Ok(())
}

fn sections(md: &Metadata, json: bool) -> Result<()> {
    let total = md.data().len();
    if json {
        let rows: Vec<_> = md
            .sections()
            .iter()
            .map(|s| {
                serde_json::json!({ "name": s.name, "offset": s.offset, "size": s.size, "end": s.end() })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    println!(
        "{:<44} {:>10} {:>10} {:>10} {:>7}",
        "section", "offset", "size", "end", "pct"
    );
    for s in md.sections() {
        println!(
            "{:<44} {:>10} {:>10} {:>10} {:>6.1}%",
            s.name,
            s.offset,
            s.size,
            s.end(),
            s.size as f64 * 100.0 / total.max(1) as f64
        );
    }
    Ok(())
}

fn images(md: &Metadata, json: bool) -> Result<()> {
    if json {
        let rows: Vec<_> = md
            .images()
            .iter()
            .enumerate()
            .map(|(i, img)| {
                let asm = usize::try_from(img.assembly_index)
                    .ok()
                    .and_then(|idx| md.assemblies().get(idx))
                    .map(|asm| md.assembly_name(asm));
                serde_json::json!({
                    "index": i,
                    "name": md.strings().get_lossy(img.name_index),
                    "assembly": asm,
                    "assemblyIndex": img.assembly_index,
                    "typeStart": img.type_start,
                    "typeCount": img.type_count,
                    "entryPoint": img.entry_point_index,
                    "token": format!("{:#010x}", img.token),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    println!(
        "{:>4} {:<40} {:<34} {:>8} {:>9} {:>10}",
        "#", "image", "assembly", "types", "typeStart", "token"
    );
    for (i, img) in md.images().iter().enumerate() {
        let name = md.strings().get_lossy(img.name_index);
        let asm = usize::try_from(img.assembly_index)
            .ok()
            .and_then(|idx| md.assemblies().get(idx))
            .map(|a| md.assembly_name(a))
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{:>4} {:<40} {:<34} {:>8} {:>9} {:>#10x}",
            i, name, asm, img.type_count, img.type_start, img.token
        );
    }
    Ok(())
}

fn type_full_name(md: &Metadata, ty: &TypeDef) -> String {
    md.type_full_name(ty)
}

fn flags_text(ty: &TypeDef) -> String {
    let mut parts = Vec::new();
    if ty.is_interface() {
        parts.push("interface");
    }
    if ty.is_abstract() {
        parts.push("abstract");
    }
    if ty.is_sealed() {
        parts.push("sealed");
    }
    if ty.is_enum() {
        parts.push("enum");
    } else if ty.is_value_type() {
        parts.push("struct");
    } else {
        parts.push("class");
    }
    parts.join(" ")
}

fn format_full_name(out: &mut String, namespace: &str, name: &str) {
    out.clear();
    if !namespace.is_empty() {
        out.push_str(namespace);
        out.push('.');
    }
    out.push_str(name);
}

fn page_with_total<T>(
    items: impl Iterator<Item = T>,
    offset: usize,
    limit: usize,
) -> (Vec<T>, usize) {
    let mut page = Vec::new();
    let mut total = 0;
    for item in items {
        if total >= offset && page.len() < limit {
            page.push(item);
        }
        total += 1;
    }
    (page, total)
}

fn types(
    md: &Metadata,
    candidates: &[TypeDef],
    namespace: Option<&str>,
    filter: Option<&str>,
    limit: usize,
    offset: usize,
    json: bool,
) -> Result<()> {
    let filter_lower = filter.map(|f| f.to_ascii_lowercase());
    let pool = md.strings();
    let mut full_name = String::new();
    let selected = candidates.iter().filter(|ty| {
        if namespace.is_none() && filter_lower.is_none() {
            return true;
        }
        let ns = pool.get_lossy_ref(ty.namespace_index);
        if namespace.is_some_and(|expected| ns != expected) {
            return false;
        }
        let Some(needle) = &filter_lower else {
            return true;
        };
        format_full_name(&mut full_name, &ns, &pool.get_lossy_ref(ty.name_index));
        contains_ignore_ascii_case(&full_name, needle)
    });
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|ty| {
                serde_json::json!({
                    "index": index_of(md, ty),
                    "fullName": type_full_name(md, ty),
                    "namespace": md.strings().get_lossy(ty.namespace_index),
                    "name": md.type_name(ty),
                    "token": format!("{:#010x}", ty.token),
                    "fieldCount": ty.field_count,
                    "methodCount": ty.method_count,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    println!(
        "{:<8} {:<12} {:<9} {:<6} {:<6} name",
        "#", "token", "fields", "methods", "flags"
    );
    for ty in page {
        println!(
            "{:<8} {:<#12x} {:<9} {:<6} {:<6} {}",
            index_of(md, ty),
            ty.token,
            ty.field_count,
            ty.method_count,
            flags_text(ty),
            type_full_name(md, ty)
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

fn index_of(md: &Metadata, ty: &TypeDef) -> usize {
    // 类型定义在数组里连续存放，用指针差求下标即可；避免为展示再建一张反查表。
    let base = md.types().as_ptr() as usize;
    let cur = ty as *const TypeDef as usize;
    (cur - base) / std::mem::size_of::<TypeDef>()
}

fn display_type(
    md: &Metadata,
    ty: &TypeDef,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let type_index = index_of(md, ty);
    // 提供了 DLL 就顺带解析：实例大小、字段偏移、字段/参数的类型名。
    let runtime = view.map(|view| {
        let sizes = view.type_sizes(type_index);
        let fields: Vec<_> = md
            .fields_of(ty)
            .iter()
            .enumerate()
            .map(|(j, f)| FieldBinding::resolve(view, md, ty, sizes, f, type_index, j))
            .collect();
        let methods: Vec<_> = md
            .methods_of(ty)
            .iter()
            .enumerate()
            .map(|(i, method)| {
                MethodBinding::resolve(view, md, method, ty.method_start as usize + i)
            })
            .collect();
        (
            sizes,
            fields,
            methods,
            TypeBinding::resolve(view, md, ty, sizes),
        )
    });

    if json {
        let fields: Vec<_> = md
            .fields_of(ty)
            .iter()
            .enumerate()
            .map(|(j, f)| {
                let extra = runtime.as_ref().map(|(_, fields, _, _)| &fields[j]);
                let mut doc = serde_json::json!({
                    "name": md.field_name(f),
                    "typeIndex": f.type_index,
                    "token": format!("{:#010x}", f.token),
                });
                if let Some(binding) = extra {
                    doc["offset"] = serde_json::json!(binding.offset);
                    doc["type"] = serde_json::json!(binding.name.type_name);
                    doc["layout"] = serde_json::json!(binding.layout);
                    if let Some(reason) = binding.name.type_error {
                        doc["typeError"] = serde_json::json!(reason);
                    }
                }
                doc
            })
            .collect();
        let methods: Vec<_> = md
            .methods_of(ty)
            .iter()
            .enumerate()
            .map(|(mi, m)| {
                let mut doc = serde_json::json!({
                    "name": md.method_name(m),
                    "returnTypeIndex": m.return_type,
                    "parameterCount": m.parameter_count,
                    "token": format!("{:#010x}", m.token),
                    "flags": format!("{:#06x}", m.flags),
                    "slot": m.slot,
                });
                if let Some(token) = m.return_parameter_token {
                    doc["returnParameterToken"] = serde_json::json!(format!("{token:#010x}"));
                }
                if let Some((_, _, methods, _)) = runtime.as_ref() {
                    let binding = &methods[mi];
                    doc["signature"] = serde_json::json!(binding.signature(md.method_name(m)));
                    doc["methodRva"] = serde_json::json!(binding.rva);
                    doc["unavailable"] = serde_json::json!(binding.unavailable);
                    doc["returnType"] = serde_json::json!(binding.return_type);
                    doc["parameters"] = serde_json::json!(binding.parameters);
                    if let Some(reason) = binding.return_type_error {
                        doc["returnTypeError"] = serde_json::json!(reason);
                    }
                } else {
                    let params: Vec<_> = md
                        .parameters_of(m)
                        .iter()
                        .map(|p| {
                            serde_json::json!({
                                "name": md.parameter_name(p),
                                "typeIndex": p.type_index,
                            })
                        })
                        .collect();
                    doc["parameters"] = serde_json::Value::Array(params);
                }
                doc
            })
            .collect();
        let properties: Vec<_> = md
            .properties_of(ty)
            .iter()
            .map(|p| {
                serde_json::json!({
                    "name": md.property_name(p),
                    "get": p.get,
                    "set": p.set,
                    "token": format!("{:#010x}", p.token),
                })
            })
            .collect();
        let events: Vec<_> = md
            .events_of(ty)
            .iter()
            .map(|e| {
                serde_json::json!({
                    "name": md.event_name(e),
                    "typeIndex": e.type_index,
                    "add": e.add,
                    "remove": e.remove,
                    "token": format!("{:#010x}", e.token),
                })
            })
            .collect();

        let mut doc = serde_json::json!({
            "index": type_index,
            "fullName": type_full_name(md, ty),
            "namespace": md.strings().get_lossy(ty.namespace_index),
            "name": md.type_name(ty),
            "token": format!("{:#010x}", ty.token),
            "flags": format!("{:#010x}", ty.flags),
            "kind": flags_text(ty),
            "parentTypeIndex": ty.parent_type_index,
            "byvalTypeIndex": ty.byval_type_index,
            "genericContainerIndex": ty.generic_container_index,
            "fields": fields,
            "methods": methods,
            "properties": properties,
            "events": events,
        });
        if let Some((sizes, bound_fields, _, binding)) = runtime.as_ref() {
            doc["binding"] = serde_json::json!(binding);
            doc["parent"] = serde_json::json!(binding.parent);
            doc["nativeSize"] = serde_json::json!(sizes.map(|s| s.native_size));
            doc["threadStaticFieldsSize"] =
                serde_json::json!(sizes.map(|s| s.thread_static_fields_size));
            doc["instanceSize"] = serde_json::json!(sizes.map(|s| s.instance_size));
            doc["staticFieldsSize"] = serde_json::json!(sizes.map(|s| s.static_fields_size));
            doc["runtimeOffsetsResolved"] =
                serde_json::json!(bound_fields.iter().all(|field| field.offset.is_some()));
        }
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }

    println!("type      {}", type_full_name(md, ty));
    println!(
        "index     {}  token {:#010x}  flags {:#010x} ({})",
        type_index,
        ty.token,
        ty.flags,
        flags_text(ty)
    );
    match runtime
        .as_ref()
        .and_then(|(_, _, _, binding)| binding.parent)
    {
        Some(parent) if !parent.is_empty() => {
            println!("parent    {} → {}", ty.parent_type_index, parent)
        }
        _ => println!("parent    {}", ty.parent_type_index),
    }
    println!("byval     {}", ty.byval_type_index);
    if let Some((sizes, _, _, _)) = runtime.as_ref() {
        if let Some(sizes) = sizes {
            println!(
                "size      instance={} native={} static={} thread_static={}",
                sizes.instance_size,
                sizes.native_size,
                sizes.static_fields_size,
                sizes.thread_static_fields_size
            );
        }
    }
    println!();
    println!("fields ({})", ty.field_count);
    for (j, f) in md.fields_of(ty).iter().enumerate() {
        let (offset, resolved) = match runtime.as_ref() {
            Some((_, fields, _, _)) => (
                fields[j]
                    .offset
                    .map(|o| format!("{o:#06x}"))
                    .unwrap_or_else(|| "?".to_string()),
                fields[j].name.type_name.unwrap_or("<unresolved>"),
            ),
            None => ("?".to_string(), "?"),
        };
        let layout = runtime
            .as_ref()
            .map(|(_, fields, _, _)| {
                let check = fields[j].layout;
                format!(
                    " {:?} {:?} {}",
                    check.storage,
                    check.status,
                    check.reason.unwrap_or("")
                )
            })
            .unwrap_or_default();
        println!(
            "  {:<40} offset={:<8} {:<44} type_index={:<8} token={:#010x}{layout}",
            md.field_name(f),
            offset,
            resolved,
            f.type_index,
            f.token
        );
    }
    println!();
    println!("methods ({})", ty.method_count);
    for (mi, m) in md.methods_of(ty).iter().enumerate() {
        let sig = match runtime.as_ref() {
            Some((_, _, methods, _)) => methods[mi].signature(md.method_name(m)),
            None => {
                let params: Vec<String> = md
                    .parameters_of(m)
                    .iter()
                    .map(|p| format!("{}:type#{}", md.parameter_name(p), p.type_index))
                    .collect();
                format!("{}({})", md.method_name(m), params.join(", "))
            }
        };
        let rva = match runtime.as_ref() {
            Some((_, _, methods, _)) => methods[mi]
                .rva
                .map(|rva| format!("{rva:#x}"))
                .unwrap_or_else(|| format!("- ({})", methods[mi].unavailable.unwrap_or("unknown"))),
            None => "-".to_string(),
        };
        println!(
            "  {:<84} token={:#010x} slot={} rva={}",
            sig, m.token, m.slot, rva
        );
    }
    if ty.property_count > 0 {
        println!();
        println!("properties ({})", ty.property_count);
        for p in md.properties_of(ty) {
            println!(
                "  {:<40} get={:<8} set={:<8} token={:#010x}",
                md.property_name(p),
                p.get,
                p.set,
                p.token
            );
        }
    }
    if ty.event_count > 0 {
        println!();
        println!("events ({})", ty.event_count);
        for e in md.events_of(ty) {
            println!(
                "  {:<40} add={:<8} remove={:<8} token={:#010x}",
                md.event_name(e),
                e.add,
                e.remove,
                e.token
            );
        }
    }
    Ok(())
}

fn methods(md: &Metadata, args: &members::Query, json: bool) -> Result<()> {
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let selected = args
        .types(md)?
        .iter()
        .flat_map(|ty| md.methods_of(ty).iter().map(move |item| (ty, item)))
        .filter(|(_, item)| contains_ignore_ascii_case(md.method_name(item), &needle));
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|&(ty, method)| {
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.method_name(method),
                    "token": format!("{:#010x}", method.token),
                    "parameterCount": method.parameter_count,
                    "returnTypeIndex": method.return_type,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ty, method) in page {
        println!(
            "{:<52} {:<36} params={:<3} token={:#010x}",
            type_full_name(md, ty),
            md.method_name(method),
            method.parameter_count,
            method.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

fn fields(md: &Metadata, args: &members::Query, json: bool) -> Result<()> {
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let selected = args
        .types(md)?
        .iter()
        .flat_map(|ty| md.fields_of(ty).iter().map(move |item| (ty, item)))
        .filter(|(_, item)| contains_ignore_ascii_case(md.field_name(item), &needle));
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|&(ty, field)| {
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.field_name(field),
                    "typeIndex": field.type_index,
                    "token": format!("{:#010x}", field.token),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ty, field) in page {
        println!(
            "{:<52} {:<36} type_index={:<8} token={:#010x}",
            type_full_name(md, ty),
            md.field_name(field),
            field.type_index,
            field.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

/// 无分配的大小写不敏感子串判断（`needle` 必须已经是小写）。
///
/// `find-fields`/`find-returns` 要对几十万个类型名做过滤，原实现每个都
/// `to_ascii_lowercase()` 分配一个 String，既慢又制造大量分配。
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

// 一个类型可能出现在大量成员上。每个下标只匹配一次，只有当前页需要持有类型名。
type TypeHit = (usize, usize, String);

fn matching_page(
    md: &Metadata,
    view: &RuntimeView<'_>,
    members: impl Iterator<Item = (usize, usize, i32)>,
    contains: &str,
    offset: usize,
    limit: usize,
) -> (Vec<TypeHit>, usize) {
    let needle = contains.to_ascii_lowercase();
    let mut matches = vec![None; view.registration().types_count as usize];
    let name = |index| view.resolved_name_ref(md, index).unwrap_or("<unresolved>");
    let hits = members.filter(|&(_, _, index)| {
        if needle.is_empty() {
            return true;
        }
        match matches.get_mut(index as usize) {
            Some(slot) => {
                *slot.get_or_insert_with(|| contains_ignore_ascii_case(name(index), &needle))
            }
            None => contains_ignore_ascii_case("<unresolved>", &needle),
        }
    });
    let (page, total) = page_with_total(hits, offset, limit);
    let page = page
        .into_iter()
        .map(|(ti, mi, index)| (ti, mi, name(index).to_owned()))
        .collect();
    (page, total)
}

fn find_fields(
    md: &Metadata,
    args: &members::Query,
    contains: &str,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let types = args.types(md)?;
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let view = view.context("find-fields 需要 --dll 才能解析字段类型名")?;
    let members = types.iter().flat_map(|ty| {
        let ti = index_of(md, ty);
        md.fields_of(ty)
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                needle.is_empty() || contains_ignore_ascii_case(md.field_name(m), &needle)
            })
            .map(move |(mi, m)| (ti, mi, m.type_index))
    });
    let (page, total) = matching_page(md, view, members, contains, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(ti, fi, resolved)| {
                let ty = &md.types()[*ti];
                let f = &md.fields_of(ty)[*fi];
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.field_name(f),
                    "typeIndex": f.type_index,
                    "token": format!("{:#010x}", f.token),
                    "type": resolved,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ti, fi, resolved) in page {
        let ty = &md.types()[ti];
        let f = &md.fields_of(ty)[fi];
        println!(
            "{:<52} {:<38} type={:<50} token={:#010x}",
            type_full_name(md, ty),
            md.field_name(f),
            resolved,
            f.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

fn find_returns(
    md: &Metadata,
    args: &members::Query,
    contains: &str,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let types = args.types(md)?;
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let view = view.context("find-returns 需要 --dll 才能解析方法返回类型名")?;
    let members = types.iter().flat_map(|ty| {
        let ti = index_of(md, ty);
        md.methods_of(ty)
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                needle.is_empty() || contains_ignore_ascii_case(md.method_name(m), &needle)
            })
            .map(move |(mi, m)| (ti, mi, m.return_type))
    });
    let (page, total) = matching_page(md, view, members, contains, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(ti, mi, resolved)| {
                let ty = &md.types()[*ti];
                let m = &md.methods_of(ty)[*mi];
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.method_name(m),
                    "parameterCount": m.parameter_count,
                    "returnType": resolved,
                    "token": format!("{:#010x}", m.token),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ti, mi, resolved) in page {
        let ty = &md.types()[ti];
        let m = &md.methods_of(ty)[mi];
        println!(
            "{:<52} {:<44} params={:<2} returns={:<50} token={:#010x}",
            type_full_name(md, ty),
            md.method_name(m),
            m.parameter_count,
            resolved,
            m.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

fn strings(
    md: &Metadata,
    filter: Option<&str>,
    limit: usize,
    offset: usize,
    json: bool,
) -> Result<()> {
    let needle = filter.map(|f| f.to_ascii_lowercase());
    let pool = md.strings();
    let selected = pool.iter().filter(|(_, text)| {
        needle
            .as_deref()
            .is_none_or(|n| contains_ignore_ascii_case(text, n))
    });
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(idx, s)| serde_json::json!({ "index": idx, "value": s }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (idx, s) in page {
        println!("{:#010x}  {s}", idx);
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpField<'a> {
    name: &'a str,
    token: u32,
    type_index: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<FieldBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldBinding<'a> {
    #[serde(flatten)]
    name: ResolvedName<'a>,
    offset: Option<i32>,
    layout: il2cpp_metadata::layout::FieldLayout,
}

impl<'a> FieldBinding<'a> {
    fn resolve(
        view: &'a RuntimeView<'_>,
        md: &Metadata,
        owner: &TypeDef,
        sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
        field: &il2cpp_metadata::FieldDef,
        index: usize,
        ordinal: usize,
    ) -> Self {
        let offset = view.field_offset(index, ordinal);
        Self {
            name: ResolvedName::new(view, md, field.type_index),
            offset,
            layout: view.field_layout(owner, sizes, field, offset),
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedName<'a> {
    type_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    type_error: Option<&'static str>,
}

impl<'a> ResolvedName<'a> {
    fn new(view: &'a RuntimeView<'_>, md: &Metadata, index: i32) -> Self {
        match view.resolved_name_ref(md, index) {
            Ok(name) => Self {
                type_name: Some(name),
                type_error: None,
            },
            Err(reason) => Self {
                type_name: None,
                type_error: Some(reason),
            },
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpMethod<'a> {
    name: &'a str,
    parameter_count: u16,
    return_type_index: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    return_parameter_token: Option<u32>,
    token: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<MethodBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MethodBinding<'a> {
    return_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    return_type_error: Option<&'static str>,
    parameters: Parameters<'a>,
    rva: Option<u32>,
    unavailable: Option<&'static str>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpParameter<'a> {
    name: &'a str,
    type_index: i32,
    #[serde(flatten)]
    resolved: ResolvedName<'a>,
}

struct Parameters<'a> {
    md: &'a Metadata,
    view: &'a RuntimeView<'a>,
    items: &'a [il2cpp_metadata::ParameterDef],
}

impl Parameters<'_> {
    fn iter(&self) -> impl Iterator<Item = DumpParameter<'_>> {
        self.items.iter().map(|p| DumpParameter {
            name: self.md.parameter_name(p),
            type_index: p.type_index,
            resolved: ResolvedName::new(self.view, self.md, p.type_index),
        })
    }
}

impl serde::Serialize for Parameters<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

// 序列化时遍历原始表，避免先为大类型收集整批字段和方法绑定。
struct Rows<I>(I);

impl<I: Iterator + Clone> serde::Serialize for Rows<I>
where
    I::Item: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpType<'a, F, M> {
    field_start: i32,
    fields: F,
    flags: u32,
    full_name: &'a str,
    index: usize,
    method_start: i32,
    methods: M,
    name: &'a str,
    namespace: &'a str,
    token: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<TypeBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TypeBinding<'a> {
    sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
    parent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_error: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_error: Option<&'static str>,
    #[serde(flatten)]
    resolved: ResolvedName<'a>,
}

impl<'a> TypeBinding<'a> {
    fn resolve(
        view: &'a RuntimeView<'_>,
        md: &Metadata,
        ty: &TypeDef,
        sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
    ) -> Self {
        let parent =
            (ty.parent_type_index != -1).then(|| ResolvedName::new(view, md, ty.parent_type_index));
        Self {
            sizes,
            size_error: sizes.is_none().then_some("size_missing"),
            parent_error: parent.as_ref().and_then(|p| p.type_error),
            parent: parent.and_then(|p| p.type_name),
            resolved: ResolvedName::new(view, md, ty.byval_type_index),
        }
    }
}

impl<'a> MethodBinding<'a> {
    fn resolve(
        view: &'a RuntimeView<'_>,
        md: &'a Metadata,
        method: &il2cpp_metadata::MethodDef,
        index: usize,
    ) -> Self {
        let body = view.method_binding(md, index);
        let ret = ResolvedName::new(view, md, method.return_type);
        Self {
            return_type: ret.type_name,
            return_type_error: ret.type_error,
            parameters: Parameters {
                md,
                view,
                items: md.parameters_of(method),
            },
            rva: body.ok(),
            unavailable: body.err(),
        }
    }

    fn signature(&self, name: &str) -> String {
        let mut text = format!("{} {name}(", self.return_type.unwrap_or("<unresolved>"));
        for (i, p) in self.parameters.iter().enumerate() {
            if i != 0 {
                text.push_str(", ");
            }
            text.push_str(p.resolved.type_name.unwrap_or("<unresolved>"));
            text.push(' ');
            text.push_str(p.name);
        }
        text.push(')');
        text
    }
}

fn dump(
    md: &Metadata,
    out: &Path,
    limit: Option<usize>,
    view: Option<&RuntimeView<'_>>,
    progress: bool,
) -> Result<()> {
    use std::io::{BufWriter, Write};

    let take = limit.unwrap_or(md.types().len()).min(md.types().len());
    let file = std::fs::File::create(out).with_context(|| format!("创建 {}", out.display()))?;
    let mut writer = BufWriter::with_capacity(1 << 20, file);

    let images: Vec<_> = md
        .images()
        .iter()
        .map(|img| {
            serde_json::json!({
                "name": md.strings().get_lossy(img.name_index),
                "typeStart": img.type_start,
                "typeCount": img.type_count,
                "token": img.token,
            })
        })
        .collect();
    write!(
        writer,
        "{{\n  \"version\": {},\n  \"fileSize\": {},\n  \"images\": ",
        md.version(),
        md.data().len()
    )?;
    serde_json::to_writer(&mut writer, &images)?;
    if let Some(view) = view {
        writer.write_all(b",\n  \"modules\": ")?;
        serde_json::to_writer(&mut writer, view.modules())?;
        writer.write_all(b",\n  \"moduleIssues\": ")?;
        serde_json::to_writer(&mut writer, view.module_issues())?;
    }
    write!(
        writer,
        ",\n  \"typeCount\": {},\n  \"exportedTypes\": {},\n  \"types\": [",
        md.types().len(),
        take
    )?;

    let mut full_name = String::new();
    let pool = md.strings();
    for (idx, ty) in md.types().iter().enumerate().take(take) {
        export::progress(progress, idx, take, idx);
        if idx > 0 {
            writer.write_all(b",\n")?;
        }
        let sizes = view.and_then(|v| v.type_sizes(idx));
        let fields = Rows(md.fields_of(ty).iter().enumerate().map(|(j, f)| DumpField {
            binding: view.map(|v| FieldBinding::resolve(v, md, ty, sizes, f, idx, j)),
            name: md.field_name(f),
            token: f.token,
            type_index: f.type_index,
        }));
        let methods = Rows(
            md.methods_of(ty)
                .iter()
                .enumerate()
                .map(|(j, m)| DumpMethod {
                    binding: view
                        .map(|v| MethodBinding::resolve(v, md, m, ty.method_start as usize + j)),
                    name: md.method_name(m),
                    parameter_count: m.parameter_count,
                    return_type_index: m.return_type,
                    return_parameter_token: m.return_parameter_token,
                    token: m.token,
                }),
        );
        let namespace = pool.get_lossy_ref(ty.namespace_index);
        format_full_name(
            &mut full_name,
            &namespace,
            &pool.get_lossy_ref(ty.name_index),
        );
        let doc = DumpType {
            binding: view.map(|v| TypeBinding::resolve(v, md, ty, sizes)),
            field_start: ty.field_start,
            fields,
            flags: ty.flags,
            full_name: &full_name,
            index: idx,
            method_start: ty.method_start,
            methods,
            name: md.type_name(ty),
            namespace: &namespace,
            token: ty.token,
        };
        serde_json::to_writer(&mut writer, &doc)?;
    }
    writer.write_all(b"\n  ]\n}\n")?;
    writer.flush()?;
    export::progress(progress, take, take, take);
    dtnext_log::diagnostic!("已导出 {take} 个类型到 {}", out.display());
    Ok(())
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
