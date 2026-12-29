use super::*;

#[derive(Parser)]
#[command(
    name = "il2cpp-metadata",
    version,
    about = "解析并查询 Unity IL2CPP global-metadata.dat（支持元数据版本 29 和 31）"
)]
pub(super) struct Cli {
    /// global-metadata.dat 路径；缺省依次取该参数、`IL2CPP_METADATA` 环境变量、官方客户端默认路径。
    #[arg(long, global = true)]
    pub(super) metadata: Option<PathBuf>,

    /// 以 JSON 输出（适合管道处理）。
    #[arg(long, global = true)]
    pub(super) json: bool,

    /// `GameAssembly.dll` 路径；提供后会额外解析字段偏移与字段/参数类型。
    #[arg(long, global = true)]
    pub(super) dll: Option<PathBuf>,

    /// 持久化全名索引目录。默认仅使用进程内索引。
    #[arg(long, global = true)]
    pub(super) cache_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub(super) command: Command,
}

#[derive(Subcommand)]
pub(super) enum Command {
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

pub(super) fn resolve_metadata_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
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
