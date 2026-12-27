use super::read_json;
use anyhow::{Context, Result, ensure};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

fn release_executable(id: &str) -> String {
    let name = crate::tool_catalog::required(id).bin();
    format!("target/release/{name}{}", std::env::consts::EXE_SUFFIX)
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
    #[arg(long, default_value_t = release_executable("server"))]
    exe: String,
    #[arg(long, default_value_t = release_executable("bench"))]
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

pub(crate) fn bench_multi(args: &[String]) -> Result<()> {
    let opts = Bench::parse_from(args);
    let source = opts.validated_source()?;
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
    let config = opts.write_config(state.path(), addr, &source)?;
    let err_log = opts.log_dir.join("server.err");
    let report = opts.log_dir.join("bench.json");
    let mut server = Server::start(&opts, config, err_log)?;
    server.wait_ready(addr)?;
    let status = opts.measure(addr, &report)?;
    server.shutdown()?;
    ensure!(status.success(), "压测程序退出 ({status})");
    opts.check_report(&report, requests)
}

impl Bench {
    fn validated_source(&self) -> Result<String> {
        ensure!(
            self.players > 0 && self.duration > 0 && self.connections > 0,
            "玩家数、测量时长和连接数必须大于 0"
        );
        for path in [Path::new(&self.exe), Path::new(&self.bench_exe)] {
            ensure!(path.is_file(), "找不到文件 {}", path.display());
        }
        let mut source = String::new();
        if let Some(path) = &self.seed_save {
            ensure!(path.is_file(), "找不到测试存档 {}", path.display());
            source.push_str(&format!("seed_save = {}\n", json!(path)));
        }
        if let Some(path) = &self.package {
            ensure!(path.is_dir(), "找不到内容包 {}", path.display());
            source.push_str(&format!("package = {}\n", json!(path)));
        }
        Ok(source)
    }

    fn write_config(&self, state: &Path, addr: SocketAddr, source: &str) -> Result<PathBuf> {
        let config = state.join("bench-multi.toml");
        let frozen = if self.real_time {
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
                self.shards,
                self.max_players_per_shard,
                json!(state.join("players")),
                json!(state.join("config.redb")),
                json!(state.join("social.redb")),
                self.snapshot_interval_ms
            ),
        )?;
        Ok(config)
    }

    fn measure(&self, addr: SocketAddr, report: &Path) -> Result<ExitStatus> {
        println!(
            "压测 {addr}，{} 玩家，{} 连接，报告写入 {}",
            self.players,
            self.connections,
            report.display()
        );
        let status = Command::new(&self.bench_exe)
            .arg("--mix")
            .arg(&self.mix)
            .arg("--json-out")
            .arg(report)
            .arg("--base-url")
            .arg(format!("http://{addr}"))
            .arg("--uid-count")
            .arg(self.players.to_string())
            .args(["--uid-prefix", "p", "--secret", "1"])
            .arg("--warmup")
            .arg(self.warmup.to_string())
            .arg("--duration")
            .arg(self.duration.to_string())
            .arg("--connections")
            .arg(self.connections.to_string())
            .arg("--rate")
            .arg(self.rate.to_string())
            .arg("--pace-spin-us")
            .arg(self.pace_spin_us.to_string())
            .status()?;
        Ok(status)
    }

    fn check_report(&self, report: &Path, requests: &[Value]) -> Result<()> {
        let result = read_json(report)?;
        if self.warmup > 0 {
            check_phase(&result["warmup"], "预热")?;
        }
        let stats = &result["measurement"];
        check_phase(stats, "测量")?;
        let operations = stats["operations"]
            .as_array()
            .filter(|a| a.len() == requests.len())
            .context("压测报告操作数与配置不符")?;
        let mut summary = vec![format!("{} players", self.players)];
        for (expected, op) in requests.iter().zip(operations) {
            if let Some(part) = self.check_operation(expected, op)? {
                summary.push(part);
            }
        }
        let label = if self.real_time {
            "INFO (real-time, not gated)"
        } else {
            "OK"
        };
        println!("BENCH-MULTI {label}: {}, failed=0", summary.join(", "));
        Ok(())
    }

    fn check_operation(&self, expected: &Value, op: &Value) -> Result<Option<String>> {
        let name = expected["name"].as_str().context("操作缺少名称")?;
        ensure!(op["name"] == name, "缺少操作 {name} 的测量结果");
        let ok = op["ok"]
            .as_u64()
            .with_context(|| format!("{name} 缺少有效的成功请求数"))?;
        ensure!(ok > 0, "{name} 无有效样本");
        let p99 = op["p99Us"]
            .as_u64()
            .with_context(|| format!("{name} 缺少有效的 p99Us"))?;
        let limit = match name {
            "syncData" => {
                ensure!(
                    self.real_time || ok >= self.players,
                    "仅测得 {ok} 次 syncData 响应，少于玩家数"
                );
                self.threshold_ms
            }
            "buildingSync" => self.building_threshold_ms,
            _ => return Ok(None),
        };
        let mut part = format!("{name} p99={:.2}ms", p99 as f64 / 1000.0);
        if !self.real_time {
            ensure!(p99 <= u64::from(limit) * 1000, "{part} 超过阈值 {limit}ms");
            part.push_str(&format!(" <= {limit}ms"));
        }
        Ok(Some(part))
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

struct Server {
    process: Child,
    err_log: PathBuf,
}

impl Server {
    fn start(opts: &Bench, config: PathBuf, err_log: PathBuf) -> Result<Self> {
        let process = Command::new(&opts.exe)
            .arg("--config")
            .arg(config)
            .arg("--launcher-stdin")
            .stdin(Stdio::piped())
            .stdout(File::create(opts.log_dir.join("server.out"))?)
            .stderr(File::create(&err_log)?)
            .spawn()
            .context("启动压测服务端失败")?;
        Ok(Self { process, err_log })
    }

    fn wait_ready(&mut self, addr: SocketAddr) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(code) = self.process.try_wait()? {
                anyhow::bail!("服务端提前退出 ({code})，见 {}", self.err_log.display());
            }
            ensure!(
                Instant::now() < deadline,
                "服务端未在 20 秒内就绪，见 {}",
                self.err_log.display()
            );
            if server_ready(addr).unwrap_or(false) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn shutdown(&mut self) -> Result<()> {
        ensure!(
            self.process.try_wait()?.is_none(),
            "服务端在测量期间退出，见 {}",
            self.err_log.display()
        );
        // wait 先关闭输入管道，服务端完成快照和 WAL 刷盘后才返回。
        let shutdown = self.process.wait()?;
        ensure!(
            shutdown.success(),
            "服务端退出失败 ({shutdown})，见 {}",
            self.err_log.display()
        );
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if !matches!(self.process.try_wait(), Ok(Some(_))) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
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
