use anyhow::{Context, Result, ensure};
use clap::Parser;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn read_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| path.display().to_string())
}

/// 启动本地开发服务端，按混合请求配置执行多玩家压测。
#[derive(Parser)]
#[command(bin_name = "cargo xtask bench-multi", no_binary_name = true)]
struct Bench {
    /// 指定独立测试存档。也可以用 --starter 从新玩家模板开始
    #[arg(long, required_unless_present = "starter")]
    seed_save: Option<PathBuf>,
    /// 使用服务端新玩家模板，不读取本地存档
    #[arg(long, conflicts_with = "seed_save")]
    starter: bool,
    /// 本地内容包目录
    #[arg(long)]
    package: Option<PathBuf>,
    /// 周期快照间隔，0 表示仅在退出时写快照
    #[arg(long, default_value_t = 0)]
    snapshot_interval_ms: u64,
    #[arg(long, default_value_t = format!("target/release/dtnext{}", std::env::consts::EXE_SUFFIX))]
    exe: String,
    #[arg(long, default_value_t = format!("target/release/dtnext-bench{}", std::env::consts::EXE_SUFFIX))]
    bench_exe: String,
    /// 显式指定请求组合；不自动选择配置或真实输入。
    #[arg(long)]
    mix: PathBuf,
    /// 仅存放报告和服务端日志；测试存档和数据库在仓库 tmp 中按次隔离。
    #[arg(long, default_value = "tmp/logs-bench-multi")]
    log_dir: PathBuf,
    #[arg(long, default_value_t = 19130)]
    port: u16,
    #[arg(long, default_value_t = 500)]
    players: u64,
    /// 预热秒数
    #[arg(long, default_value_t = 5)]
    warmup: u64,
    /// 正式测量秒数
    #[arg(long, default_value_t = 10)]
    duration: u64,
    #[arg(long, default_value_t = 64)]
    connections: usize,
    #[arg(long, default_value_t = 4)]
    shards: usize,
    #[arg(long, default_value_t = 512)]
    max_players_per_shard: usize,
    /// syncData 的 p99 上限
    #[arg(long, default_value_t = 20)]
    threshold_ms: u32,
    /// buildingSync 的 p99 上限
    #[arg(long, default_value_t = 20)]
    building_threshold_ms: u32,
    /// 使用实时时钟，只报告延迟，不检查 p99 上限
    #[arg(long)]
    real_time: bool,
    /// 全局每秒请求数，0 表示不限速
    #[arg(long, default_value_t = 0)]
    rate: u64,
    /// 定速压测时在每个时间槽末尾忙等的微秒数。增大此值可减小唤醒误差，会占用发压端 CPU
    #[arg(long, default_value_t = 0, requires = "rate")]
    pace_spin_us: u64,
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn check_phase(stats: &Value, label: &str) -> Result<()> {
    let failed = stats["failed"]
        .as_u64()
        .with_context(|| format!("{label}缺少失败数"))?;
    let missed = stats["missed"]
        .as_u64()
        .with_context(|| format!("{label}缺少漏发数"))?;
    ensure!(
        failed == 0 && missed == 0,
        "{label}失败 {failed}，漏发 {missed}"
    );
    ensure!(
        stats["ok"].as_u64().is_some_and(|n| n > 0),
        "{label}无成功请求"
    );
    Ok(())
}

fn server_ready(addr: SocketAddr) -> std::io::Result<bool> {
    let timeout = Duration::from_secs(1);
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "GET /general/v1/server_time HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let mut status = String::new();
    BufReader::new(stream).read_line(&mut status)?;
    Ok(status.split_whitespace().nth(1) == Some("200"))
}

pub(crate) fn bench_multi(args: &[String]) -> Result<()> {
    let opts = Bench::parse_from(args);
    ensure!(
        opts.players > 0 && opts.duration > 0 && opts.connections > 0,
        "玩家数、测量时长和连接数必须大于 0"
    );
    for path in [Path::new(&opts.exe), Path::new(&opts.bench_exe)] {
        ensure!(path.is_file(), "找不到文件 {}", path.display());
    }
    let mut source = String::new();
    if let Some(path) = &opts.seed_save {
        ensure!(path.is_file(), "找不到测试存档 {}", path.display());
        source.push_str(&format!("seed_save = {}\n", json!(path)));
    }
    if let Some(path) = &opts.package {
        ensure!(path.is_dir(), "找不到内容包 {}", path.display());
        source.push_str(&format!("package = {}\n", json!(path)));
    }
    let mix = read_json(&opts.mix)?;
    let requests = mix["requests"]
        .as_array()
        .filter(|a| !a.is_empty())
        .context("混合请求列表为空")?;
    let addr = SocketAddr::from(([127, 0, 0, 1], opts.port));
    ensure!(opts.port != 0, "端口必须大于 0");
    drop(TcpListener::bind(addr).with_context(|| format!("本地端口不可用 {addr}"))?);

    // 每次从空存档目录启动，不能递归清空调用方指定的日志目录。
    fs::create_dir_all(&opts.log_dir)?;
    let state = crate::scratch_dir("bench-")?;
    let config = state.path().join("bench-multi.toml");
    let frozen = if opts.real_time {
        ""
    } else {
        "frozen_time = 1700000000"
    };
    fs::write(
        &config,
        format!(
            r#"listen = "{addr}"
arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0"
shards = {}
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
{frozen}
max_players_per_shard = {}
log_dir = {}
config_path = {}
social_path = {}
snapshot_interval_ms = {}
{source}
"#,
            opts.shards,
            opts.max_players_per_shard,
            json!(state.path().join("players")),
            json!(state.path().join("config.redb")),
            json!(state.path().join("social.redb")),
            opts.snapshot_interval_ms
        ),
    )?;
    let err_log = opts.log_dir.join("server.err");
    let report = opts.log_dir.join("bench.json");
    let mut server = Server(
        Command::new(&opts.exe)
            .arg("--config")
            .arg(config)
            .arg("--launcher-stdin")
            .stdin(Stdio::piped())
            .stdout(File::create(opts.log_dir.join("server.out"))?)
            .stderr(File::create(&err_log)?)
            .spawn()
            .context("启动压测服务端失败")?,
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(code) = server.0.try_wait()? {
            anyhow::bail!("服务端提前退出 ({code})，见 {}", err_log.display());
        }
        ensure!(
            Instant::now() < deadline,
            "服务端未在 20 秒内就绪，见 {}",
            err_log.display()
        );
        if server_ready(addr).unwrap_or(false) {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    println!(
        "压测 {addr}，{} 玩家，{} 连接，报告写入 {}",
        opts.players,
        opts.connections,
        report.display()
    );
    let status = Command::new(&opts.bench_exe)
        .arg("--mix")
        .arg(&opts.mix)
        .arg("--json-out")
        .arg(&report)
        .arg("--base-url")
        .arg(format!("http://{addr}"))
        .arg("--uid-count")
        .arg(opts.players.to_string())
        .args(["--uid-prefix", "p", "--secret", "1"])
        .arg("--warmup")
        .arg(opts.warmup.to_string())
        .arg("--duration")
        .arg(opts.duration.to_string())
        .arg("--connections")
        .arg(opts.connections.to_string())
        .arg("--rate")
        .arg(opts.rate.to_string())
        .arg("--pace-spin-us")
        .arg(opts.pace_spin_us.to_string())
        .status()?;
    ensure!(
        server.0.try_wait()?.is_none(),
        "服务端在测量期间退出，见 {}",
        err_log.display()
    );
    // wait 先关闭输入管道，服务端完成快照和 WAL 刷盘后才返回。
    let shutdown = server.0.wait()?;
    ensure!(
        shutdown.success(),
        "服务端退出失败 ({shutdown})，见 {}",
        err_log.display()
    );
    ensure!(status.success(), "压测程序退出 ({status})");
    let result = read_json(&report)?;
    if opts.warmup > 0 {
        check_phase(&result["warmup"], "预热")?;
    }
    let stats = &result["measurement"];
    check_phase(stats, "测量")?;
    let operations = stats["operations"]
        .as_array()
        .filter(|a| a.len() == requests.len())
        .context("压测报告操作数与配置不符")?;
    let mut summary = vec![format!("{} players", opts.players)];
    for (expected, op) in requests.iter().zip(operations) {
        let name = expected["name"].as_str().context("操作缺少名称")?;
        ensure!(op["name"] == name, "缺少操作 {name} 的测量结果");
        let ok = op["ok"].as_u64().with_context(|| format!("{name} 缺少有效的成功请求数"))?;
        ensure!(ok > 0, "{name} 无有效样本");
        let p99 = op["p99Us"]
            .as_u64()
            .with_context(|| format!("{name} 缺少有效的 p99Us"))?;
        let limit = match name {
            "syncData" => {
                ensure!(
                    opts.real_time || ok >= opts.players,
                    "仅测得 {ok} 次 syncData 响应，少于玩家数"
                );
                opts.threshold_ms
            }
            "buildingSync" => opts.building_threshold_ms,
            _ => continue,
        };
        let mut part = format!("{name} p99={:.2}ms", p99 as f64 / 1000.0);
        if !opts.real_time {
            ensure!(p99 <= u64::from(limit) * 1000, "{part} 超过阈值 {limit}ms");
            part.push_str(&format!(" <= {limit}ms"));
        }
        summary.push(part);
    }
    let label = if opts.real_time {
        "INFO (real-time, not gated)"
    } else {
        "OK"
    };
    println!("BENCH-MULTI {label}: {}, failed=0", summary.join(", "));
    Ok(())
}

/// 从匹配客户端版本的 C# 类型声明更新卫戍协议的活动表结构。
#[derive(Parser)]
#[command(bin_name = "cargo xtask autochess-schema", no_binary_name = true)]
struct AutoChessSchema {
    #[arg(long)]
    reference: PathBuf,
    #[arg(long, default_value = "data/schemas/activity_table.json")]
    schema: PathBuf,
}

enum Declaration {
    Enum(Map<String, Value>),
    Class {
        base: String,
        fields: Vec<(String, String)>,
    },
}

fn declarations(path: &Path) -> Result<HashMap<String, Declaration>> {
    let header = Regex::new(
        r"^public (?:sealed |abstract |static )?(class|struct|enum) ([\w.]+)(?: : (.*))?",
    )?;
    let constant = Regex::new(r"^\s+public const \S+ (\w+) = (-?\d+);")?;
    let field = Regex::new(r"^\s+public (.+?) (\w+);")?;
    let mut types = HashMap::new();
    let mut current = None;
    for line in
        BufReader::new(File::open(path).with_context(|| path.display().to_string())?).lines()
    {
        let line = line?;
        let line = line.trim_start_matches('\u{feff}');
        if let Some(m) = header.captures(line) {
            let decl = if &m[1] == "enum" {
                Declaration::Enum(Map::new())
            } else {
                Declaration::Class {
                    base: m.get(3).map_or("", |s| s.as_str()).to_owned(),
                    fields: Vec::new(),
                }
            };
            current = Some(m[2].to_owned());
            types.insert(m[2].to_owned(), decl);
        } else if line == "}" || line.trim_start().starts_with("// Methods") {
            current = None;
        } else if let Some(decl) = current.as_ref().and_then(|name| types.get_mut(name)) {
            match decl {
                Declaration::Enum(items) => {
                    if let Some(m) = constant.captures(line) {
                        items.insert(m[1].to_owned(), m[2].parse::<i64>()?.into());
                    }
                }
                Declaration::Class { fields, .. } => {
                    if let Some(m) = field.captures(line) {
                        if !["static ", "const ", "readonly "]
                            .iter()
                            .any(|p| m[1].starts_with(*p))
                        {
                            fields.push((m[2].to_owned(), m[1].to_owned()));
                        }
                    }
                }
            }
        }
    }
    Ok(types)
}

fn split_at_top_level_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return (s[..i].trim(), Some(s[i + 1..].trim())),
            _ => {}
        }
    }
    (s.trim(), None)
}

struct Schema<'a> {
    types: &'a HashMap<String, Declaration>,
    data: &'a mut Value,
    generated: Map<String, Value>,
}

impl Schema<'_> {
    fn vector(&mut self, item: String, element: bool) -> String {
        let vector = format!("vec:{item}");
        if !element {
            return vector;
        }
        let wrapper = format!("list_{item}");
        self.generated.insert(
            wrapper.clone(),
            json!([{"name":"Items", "type":vector, "slot":4}]),
        );
        wrapper
    }

    fn convert(&mut self, ty: &str, element: bool) -> Result<String> {
        let scalar = match ty {
            "System.String" => "string",
            "System.Boolean" => "bool",
            "System.Int32" => "int",
            "System.UInt32" => "uint",
            "System.Int64" => "long",
            "System.UInt64" => "ulong",
            "System.Byte" => "ubyte",
            "System.SByte" => "byte",
            "System.Int16" => "short",
            "System.UInt16" => "ushort",
            "System.Single" => "float",
            "System.Double" => "double",
            _ => "",
        };
        if !scalar.is_empty() {
            return Ok(scalar.to_owned());
        }
        let generic = |prefix| ty.strip_prefix(prefix).and_then(|s| s.strip_suffix('>'));
        if let Some(item) =
            generic("System.Collections.Generic.List<").or_else(|| ty.strip_suffix("[]"))
        {
            let item = self.convert(item.trim(), true)?;
            return Ok(self.vector(item, element));
        }
        // VersionPatchData<T> 按基类 Dictionary<string, T> 序列化。
        if let Some(item) = generic("Torappu.VersionPatchData<") {
            return self.convert(
                &format!("System.Collections.Generic.Dictionary<System.String,{item}>"),
                element,
            );
        }
        if let Some(args) = generic("System.Collections.Generic.Dictionary<")
            .or_else(|| generic("Torappu.ListDict<"))
        {
            let (key, value) = split_at_top_level_comma(args);
            let value = value
                .filter(|s| split_at_top_level_comma(s).1.is_none())
                .with_context(|| format!("字典类型无效 {ty}"))?;
            let key = self.convert(key, true)?;
            let value = self.convert(value, false)?;
            let pair = format!("dict__{key}__{value}");
            self.generated.insert(
                pair.clone(),
                json!([
                    {"name":"Key", "type":key, "slot":4},
                    {"name":"Value", "type":value, "slot":6}
                ]),
            );
            return Ok(self.vector(pair, element));
        }
        let id = ty.replace('.', "_");
        let (base, fields) = match self
            .types
            .get(ty)
            .with_context(|| format!("不支持的卫戍协议字段类型 {ty}"))?
        {
            Declaration::Enum(items) => {
                self.data["enums"][format!("enum__{id}")] = Value::Object(items.clone());
                return Ok("enum".to_owned());
            }
            Declaration::Class { base, fields } => (split_at_top_level_comma(base).0, fields),
        };
        if fields.is_empty()
            && (base.starts_with("System.Collections.Generic.List<")
                || base.starts_with("System.Collections.Generic.Dictionary<"))
        {
            return self.convert(base, element);
        }
        let name = format!("clz_{id}");
        if self.generated.contains_key(&name)
            || (!ty.starts_with("Torappu.ActAutoChess")
                && !ty.starts_with("Torappu.AutoChess")
                && self.data["tables"].get(&name).is_some())
        {
            return Ok(name);
        }
        // 先占位，允许字段递归引用本表。
        self.generated.insert(name.clone(), Value::Null);
        let mut result = Vec::with_capacity(fields.len());
        for (i, (field, field_type)) in fields.iter().enumerate() {
            let mut chars = field.chars();
            let first = chars.next().context("字段名为空")?.to_uppercase();
            let field = format!("{first}{}", chars.as_str());
            let field_type = self.convert(field_type, false)?;
            result.push(json!({"name":field, "type":field_type, "slot":4 + 2 * i}));
        }
        self.generated.insert(name.clone(), Value::Array(result));
        Ok(name)
    }
}

pub(crate) fn autochess_schema(args: &[String]) -> Result<()> {
    let opts = AutoChessSchema::parse_from(args);
    let mut data = read_json(&opts.schema)?;
    ensure!(
        data["tables"].is_object() && data["enums"].is_object(),
        "活动表 schema 缺少 tables 或 enums"
    );
    let types = declarations(&opts.reference)?;
    // 按本版字段重新收集卫戍协议专属枚举，避免已删除的字段留下孤立定义。
    data["enums"].as_object_mut().context("缺少活动表枚举")?.retain(|name, _| {
        !name.starts_with("enum__Torappu_AutoChess") && !name.starts_with("enum__Torappu_ActAutoChess")
    });
    let mut schema = Schema {
        types: &types,
        data: &mut data,
        generated: Map::new(),
    };
    schema.convert("Torappu.ActAutoChessData", false)?;
    schema.convert("Torappu.AutoChessData", false)?;
    let version = schema.convert("Torappu.VersionPatchData<Torappu.ActAutoChessData>", false)?;
    let generated = schema.generated;
    let count = generated.len();
    let tables = data["tables"].as_object_mut().context("缺少活动表结构")?;
    let pair = "dict__string__clz_Torappu_VersionPatchData_1_Torappu_ActAutoChessData_";
    let value = tables
        .get_mut(pair)
        .and_then(Value::as_array_mut)
        .and_then(|fields| fields.iter_mut().find(|field| field["name"] == "Value"))
        .context("活动表缺少卫戍协议版本映射")?;
    value["type"] = Value::String(version);
    tables.extend(generated);
    // 2.7.91 声明中的两个枚举偏移一位。V3_1 FBO 槽位与 2.7.92 原生元数据一致。
    data["enums"]["enum__Torappu_ActAutoChessModeType"] = json!({
        "NONE":-1, "LOCAL":0, "SINGLE":1, "MULTI":2
    });
    data["enums"]["enum__Torappu_ActAutoChessModeDifficultyType"] = json!({
        "NONE":-1, "TRAINING":0, "FUNNY":1, "NORMAL":2, "HARD":3, "ABYSS":4, "FAST":5
    });
    let mut output =
        tempfile::NamedTempFile::new_in(opts.schema.parent().context("schema 路径无效")?)?;
    writeln!(output, "{data}")?;
    output.persist(&opts.schema)?;
    println!(
        "已根据 {} 更新卫戍协议的 {count} 张表",
        opts.reference.display()
    );
    Ok(())
}
