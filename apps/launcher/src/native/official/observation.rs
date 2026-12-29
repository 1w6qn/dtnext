use super::super::{client, os};
use crate::backend;
use anyhow::{Result, ensure};
use dtnext_ops::official_observation::{self as safe, SafePage, SafeRecord, Source};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
const LIMIT: u64 = 8 << 20;
const FILES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    UpdateBridge,
    LaunchOfficial,
    VerifyClient,
    BridgeUnavailable,
    AccessDenied,
    ConnectionTimedOut,
    EnableMonitor,
    SessionActive,
    Unsupported,
}
impl Block {
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::UpdateBridge => "先退出游戏，再更新客户端桥。",
            Self::LaunchOfficial => "请先启动官服 PC 客户端。",
            Self::VerifyClient => "无法核对当前官服进程。",
            Self::BridgeUnavailable => "客户端未连接。",
            Self::AccessDenied => "请以管理员身份打开 DoctorateNext。",
            Self::ConnectionTimedOut => "客户端连接超时，请重试。",
            Self::EnableMonitor => "请开启网络监控插件（默认设置）。",
            Self::SessionActive => "已有抓包任务，请等待结束。",
            Self::Unsupported => "当前客户端不支持实时抓包。",
        }
    }
    pub(crate) const fn button(self) -> Option<&'static str> {
        match self {
            Self::UpdateBridge => Some("更新桥"),
            Self::LaunchOfficial => Some("启动官服"),
            Self::VerifyClient | Self::BridgeUnavailable => Some("客户端"),
            Self::EnableMonitor => Some("插件管理"),
            _ => None,
        }
    }
}
impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}
impl std::error::Error for Block {}
/// Classify only fixed diagnostics emitted by the verified local bridge CLI.
/// Discard raw diagnostics; never forward them to the GUI or exports.
pub(crate) fn bridge_failure(stderr: &[u8]) -> Block {
    let text = String::from_utf8_lossy(stderr);
    if text.contains("(os error 5)") {
        Block::AccessDenied
    } else if text.contains("safe observation pipe server PID mismatch") {
        Block::VerifyClient
    } else if text.contains("桥交换超时") || text.contains("(os error 121)") {
        Block::ConnectionTimedOut
    } else if text.contains("bridge lacks compatible safe observation capability")
        || text.contains("safe observation capability mismatch")
    {
        Block::UpdateBridge
    } else {
        Block::BridgeUnavailable
    }
}
fn producer_status(status: &SafePage) -> Result<()> {
    if !status.supported {
        return Err(Block::Unsupported.into());
    }
    if status.active {
        return Err(Block::SessionActive.into());
    }
    if !status.producer_ready {
        return Err(Block::EnableMonitor.into());
    }
    Ok(())
}
/// Read-only connection status; never starts collection or asks for records.
pub(crate) fn preflight(repo: &Path) -> Result<()> {
    let (cli, pid) = client::official_observation_target(repo)?;
    let probe = Live {
        cli,
        pid,
        session: 0,
        since: 0,
    };
    producer_status(&probe.call("status")?)
}

#[derive(Clone)]
pub(crate) struct Live {
    pub(crate) cli: PathBuf,
    pub(crate) pid: u32,
    pub(crate) session: u64,
    pub(crate) since: u64,
}
impl Live {
    pub(crate) fn start(repo: &Path) -> Result<(Self, SafePage)> {
        let (cli, pid) = client::official_observation_target(repo)?;
        let mut this = Self {
            cli,
            pid,
            session: 0,
            since: 0,
        };
        producer_status(&this.call("status")?)?;
        let page = this.call("start")?;
        ensure!(
            page.active && page.session != 0 && page.producer_ready,
            "无法开始抓包，请重试。"
        );
        this.session = page.session;
        Ok((this, page))
    }
    pub(crate) fn poll(&self, repo: &Path, stop: bool) -> Result<SafePage> {
        client::official_observation_pid(repo, self.pid)?;
        let page = self.call(if stop { "stop" } else { "list" })?;
        ensure!(
            page.session == self.session && (stop || (page.active && page.producer_ready)),
            "抓包已停止，请重新开始。"
        );
        Ok(page)
    }
    fn call(&self, action: &str) -> Result<SafePage> {
        let pid = self.pid.to_string();
        let session = self.session.to_string();
        let since = self.since.to_string();
        let mut args = vec!["safe-network", "--expected-pid", &pid, action];
        if matches!(action, "list" | "stop") {
            args.extend(["--session", &session, "--since", &since]);
        }
        if action == "list" {
            args.extend(["--limit", "200"]);
        }
        let bytes = client::official_observation_output(&self.cli, &args)?;
        let mut page: SafePage =
            serde_json::from_slice(&bytes).map_err(|_| Block::BridgeUnavailable)?;
        if page.capability != safe::CAPABILITY || page.rows.len() > safe::MAX_RECORDS {
            return Err(Block::UpdateBridge.into());
        }
        page.rows = page
            .rows
            .into_iter()
            .filter(|r| r.source == Source::LiveOfficial)
            .filter_map(SafeRecord::checked)
            .collect();
        page.adapters.retain(|a| safe::supported_adapter(a)); // never expose arbitrary producer strings.
        Ok(page)
    }
}

pub(crate) fn import(path: &Path) -> Result<Vec<SafeRecord>> {
    ensure!(
        path.is_file() && os::plain(path) && backend::safe_path(path),
        "仅支持明确选择的普通本地日志文件"
    );
    let bytes = backend::read_limit(path, safe::MAX_IMPORT_BYTES as u64)
        .map_err(|_| anyhow::anyhow!("日志不可读或超过 32 MiB"))?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let rows = if let Ok(doc) = serde_json::from_slice::<serde_json::Value>(bytes) {
        if doc.get("log").is_some() {
            import_har(&doc)
        } else {
            safe::import_document(&doc)
        }
    } else {
        bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .filter_map(|doc| safe::project_import(&doc))
            .take(safe::MAX_RECORDS)
            .collect()
    };
    ensure!(!rows.is_empty(), "没有可导入的记录。");
    Ok(rows)
}
pub(crate) struct Export {
    dir: PathBuf,
    current: usize,
    bytes: u64,
}
impl Export {
    pub(crate) fn new(repo: &Path) -> Result<Self> {
        let root = backend::subdirs(
            repo,
            &["run", "native-gpui", "reports", "official-observation"],
        )?;
        ensure!(
            os::plain(&root) && root == repo.join("run/native-gpui/reports/official-observation"),
            "报告目录不是仓库内受控普通目录"
        );
        let dir = root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        ensure!(os::plain(&dir), "报告会话目录无效");
        Ok(Self {
            dir,
            current: 0,
            bytes: 0,
        })
    }
    pub(crate) fn append(&mut self, records: &[SafeRecord]) -> Result<()> {
        ensure!(os::plain(&self.dir), "报告会话目录失效");
        for record in records
            .iter()
            .cloned()
            .filter_map(SafeRecord::checked)
            .filter(SafeRecord::completed)
        {
            let mut line = serde_json::to_vec(&record)?;
            line.push(b'\n');
            ensure!(line.len() as u64 <= LIMIT, "单条记录超过导出上限");
            if self.bytes + line.len() as u64 > LIMIT {
                self.current = (self.current + 1) % FILES;
                self.bytes = 0;
            }
            let path = self
                .dir
                .join(format!("observation-{}.jsonl", self.current + 1));
            let mut opts = fs::OpenOptions::new();
            opts.write(true);
            if self.bytes == 0 {
                if path.exists() {
                    ensure!(path.is_file() && os::plain(&path), "拒绝替换非普通导出文件");
                    opts.truncate(true);
                } else {
                    opts.create_new(true);
                }
            } else {
                ensure!(
                    path.is_file() && os::plain(&path) && path.metadata()?.len() == self.bytes,
                    "导出文件已在外部发生变化"
                );
                opts.append(true);
            }
            let mut file = opts.open(&path)?;
            file.write_all(&line)?;
            self.bytes += line.len() as u64;
        }
        Ok(())
    }
    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }
}
pub(crate) fn manual(repo: &Path, records: &[SafeRecord]) -> Result<PathBuf> {
    let mut exporter = Export::new(repo)?;
    exporter.append(records)?;
    Ok(exporter.dir)
}

fn import_har(doc: &serde_json::Value) -> Vec<SafeRecord> {
    let log = &doc["log"];
    if log["version"] != "1.2"
        || log["creator"]["name"] != "DTNext network capture"
        || log["creator"]["version"] != "1"
    {
        return vec![];
    }
    log["entries"].as_array().into_iter().flatten().take(safe::MAX_RECORDS).filter_map(|e|{
        let m=&e["_dtnext"];
        let _=m["transport"].as_str()?;
        let seq=m["seq"].as_u64()?;
        let at=u64::try_from(chrono::DateTime::parse_from_rfc3339(e["startedDateTime"].as_str()?).ok()?.timestamp_millis()).ok()?;
        let request=&e["request"];let response=&e["response"];
        let projected=serde_json::json!({
            "kind":"http","seq":seq,"startedAtMs":at,"durationMs":e["time"].as_u64(),"state":m["state"].as_str()?,
            "method":request["method"].as_str()?,"url":request["url"].as_str()?,"status":response["status"].as_u64(),
            "request":{"body":request["postData"]["text"].as_str(),"bodyBytes":request["bodySize"].as_u64(),"bodyTruncated":m["requestBodyTruncated"].as_bool()?},
            "response":{"body":response["content"]["text"].as_str(),"bodyBytes":response["bodySize"].as_u64(),"bodyTruncated":m["responseBodyTruncated"].as_bool()?}
        });
        safe::project_import(&projected)
    }).collect()
}
