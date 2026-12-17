use crate::{
    Page,
    backend::command,
    reports::{Output, Report},
};
#[cfg(windows)]
use anyhow::bail;
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cancellation {
    Allowed,
    WaitForReceipt,
}

pub(crate) struct TaskCommand {
    command: ProcessCommand,
    directory: PathBuf,
    output: Output,
    cancellation: Cancellation,
    timeout: Option<Duration>,
}

enum ProcessCommand {
    Ready(Command),
    WithInput(Box<dyn FnOnce() -> Result<(Command, Vec<u8>)> + Send>),
    Deferred(Box<dyn FnOnce() -> Result<Command> + Send>),
}

impl TaskCommand {
    pub fn with_read_timeout(mut self, timeout: Duration) -> Self {
        if self.cancellation == Cancellation::Allowed {
            self.timeout = Some(timeout);
        }
        self
    }

    pub fn with_report(mut self, report: Report) -> Self {
        self.output = Output::Json(report);
        self
    }

    pub fn json(command: Command, directory: PathBuf, report: Report) -> Self {
        Self {
            command: ProcessCommand::Ready(command),
            directory,
            output: Output::Json(report),
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }

    /// 后台读取的敏感输入仅经匿名管道送入工具，不出现在命令行和报告目录。
    pub fn json_with_input(
        prepare: impl FnOnce() -> Result<(Command, Vec<u8>)> + Send + 'static,
        directory: PathBuf,
        report: Report,
    ) -> Self {
        Self {
            command: ProcessCommand::WithInput(Box::new(prepare)),
            directory,
            output: Output::Json(report),
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }

    pub fn deferred_json(
        prepare: impl FnOnce() -> Result<Command> + Send + 'static,
        directory: PathBuf,
        report: Report,
    ) -> Self {
        Self {
            command: ProcessCommand::Deferred(Box::new(prepare)),
            directory,
            output: Output::Json(report),
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }

    pub fn mutation(command: Command, directory: PathBuf) -> Self {
        Self {
            command: ProcessCommand::Ready(command),
            directory,
            output: Output::Json(Report::Preview),
            cancellation: Cancellation::WaitForReceipt,
            timeout: None,
        }
    }

    pub fn build(command: Command, directory: PathBuf) -> Self {
        Self {
            command: ProcessCommand::Ready(command),
            directory,
            output: Output::BuildLog,
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }
}

struct Running {
    job: Job,
    output: Output,
}

#[derive(Default)]
pub(crate) struct Tasks {
    running: Option<Running>,
    pub origin: Option<Page>,
    pub results: BTreeMap<Page, ToolResult>,
    pub directory: Option<PathBuf>,
    pub lines: Vec<String>,
    pub status: String,
    pub visual: Option<crate::visual::Visual>,
}

pub(crate) struct ToolResult {
    pub status: String,
    pub lines: Vec<String>,
    pub directory: Option<PathBuf>,
    pub visual: Option<crate::visual::Visual>,
}

pub(crate) enum Update {
    Pending,
    Changed,
    Complete {
        output: Output,
        status: ExitStatus,
        report: Option<Result<serde_json::Value>>,
    },
}

impl Tasks {
    pub fn remember_tool_result(&mut self) {
        if let Some(page) = self.origin.filter(|page| {
            matches!(
                page,
                Page::Releases
                    | Page::Solve
                    | Page::Replay
                    | Page::Planner
                    | Page::Maintenance
                    | Page::Versions
                    | Page::Client
                    | Page::Official
            )
        }) {
            self.results.insert(
                page,
                ToolResult {
                    status: self.status.clone(),
                    lines: self.lines.clone(),
                    directory: self.directory.clone(),
                    visual: self.visual.take(),
                },
            );
        }
    }

    pub fn reject(&mut self, page: Page, message: String) {
        self.origin = Some(page);
        self.directory = None;
        self.lines.clear();
        self.visual = None;
        self.status = message;
        self.remember_tool_result();
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn can_cancel(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|task| task.job.policy == Cancellation::Allowed)
    }

    pub fn cancel(&mut self) {
        if self
            .running
            .as_ref()
            .is_some_and(|task| task.job.request_cancel())
        {
            self.status = "正在取消…".into();
        }
    }

    pub fn prevent_close(&mut self) -> bool {
        let Some(task) = &self.running else {
            return false;
        };
        self.status = if task.job.request_cancel() {
            "正在停止任务。结束后再关闭窗口。".into()
        } else {
            "正在等待写操作回执；请等结果返回再关闭。".into()
        };
        true
    }

    pub fn try_start(&mut self, spec: TaskCommand, page: Page) -> bool {
        if self.busy() {
            return false;
        }
        dtnext_log::info!(page = ?page, directory = %spec.directory.display(), "tool task started");
        let path = spec.directory.join(spec.output.file_name());
        let job = spawn_process(spec.command, path.clone(), spec.output, spec.cancellation, spec.timeout);
        self.running = Some(Running {
            job,
            output: spec.output,
        });
        self.directory = Some(spec.directory);
        self.origin = Some(page);
        self.results.remove(&page);
        self.lines.clear();
        self.visual = None;
        self.status = "正在运行…".into();
        true
    }

    pub fn poll(&mut self) -> Update {
        if self.running.is_none() {
            return Update::Pending;
        }
        let update = if self.drain_logs() { Update::Changed } else { Update::Pending };
        let Some(task) = &self.running else { return update };
        let event = match task.job.rx.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return update,
            Err(mpsc::TryRecvError::Disconnected) => {
                Event::Finished(Err(anyhow::anyhow!("工具任务提前退出")))
            }
        };
        // The producer can append between the first drain and terminal receipt.
        self.drain_logs();
        match event {
                Event::Finished(Ok((status, report))) => {
                    dtnext_log::info!(success = status.success(), code = status.code(), "tool task finished");
                    let task = self.running.take().expect("polled task");
                    return Update::Complete {
                        output: task.output,
                        status,
                        report,
                    };
                }
                Event::Finished(Err(error)) => {
                    dtnext_log::error!(error = %dtnext_log::sanitize(&format!("{error:#}")), "tool task failed");
                    self.status = format!("任务错误：{error:#}");
                    self.running = None;
                    return Update::Changed;
                }
                Event::Cancelled => {
                    dtnext_log::info!("tool task cancelled");
                    self.status = "已取消，已生成的文件保留。".into();
                    self.running = None;
                    return Update::Changed;
                }
        }
    }

    fn drain_logs(&mut self) -> bool {
        let Some(task) = &self.running else { return false };
        let pending = task.job.logs.lock().unwrap_or_else(|p| p.into_inner()).take();
        let changed = pending.phase.is_some() || pending.dropped != 0 || !pending.lines.is_empty();
        if let Some(phase) = pending.phase { self.status = phase; }
        for line in pending.lines { self.push_line(line); }
        if pending.dropped != 0 {
            self.push_line(format!("日志显示已合并 {} 条旧记录；超长行会截断，详情见工具日志。", pending.dropped));
        }
        changed
    }

    fn push_line(&mut self, line: String) {
        if self.lines.len() >= 80 {
            self.lines.remove(0);
        }
        self.lines.push(line);
    }
}

const LOG_BYTES: usize = 128 * 1024;
const LOG_LINES: usize = 128;
const RAW_LINE_BYTES: usize = 16 * 1024;

#[derive(Default)]
struct PendingLogs {
    lines: VecDeque<String>,
    bytes: usize,
    dropped: usize,
    phase: Option<String>,
}

impl PendingLogs {
    fn push(&mut self, line: String) {
        if let Some(phase) = line.strip_prefix("DTNEXT-PHASE ") {
            self.phase = Some(phase.to_owned());
        }
        while self.lines.len() >= LOG_LINES || self.bytes + line.len() > LOG_BYTES {
            let Some(old) = self.lines.pop_front() else { break };
            self.bytes -= old.len();
            self.dropped += 1;
        }
        self.bytes += line.len();
        self.lines.push_back(line);
    }

    fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

/// Consume the complete line, but never allocate for its unbounded tail.
fn bounded_line(reader: &mut impl BufRead, out: &mut Vec<u8>) -> std::io::Result<Option<bool>> {
    out.clear();
    let mut truncated = false;
    let mut saw_bytes = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(saw_bytes.then_some(truncated));
        }
        saw_bytes = true;
        let end = available.iter().position(|byte| *byte == b'\n');
        let consumed = end.map_or(available.len(), |n| n + 1);
        let content = end.unwrap_or(available.len());
        let keep = content.min(RAW_LINE_BYTES - out.len());
        out.extend_from_slice(&available[..keep]);
        truncated |= keep < content;
        reader.consume(consumed);
        if end.is_some() {
            if !truncated && out.last() == Some(&b'\r') {
                out.pop();
            }
            return Ok(Some(truncated));
        }
    }
}

enum Event {
    Finished(Result<(ExitStatus, Option<Result<serde_json::Value>>)>),
    Cancelled,
}
struct Job {
    rx: mpsc::Receiver<Event>,
    logs: Arc<Mutex<PendingLogs>>,
    cancel: Arc<AtomicBool>,
    supervisor: Option<thread::JoinHandle<()>>,
    policy: Cancellation,
}
impl Job {
    fn request_cancel(&self) -> bool {
        if self.policy == Cancellation::WaitForReceipt {
            return false;
        }
        self.cancel.store(true, Ordering::Relaxed);
        true
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.request_cancel();
        if let Some(task) = self.supervisor.take() {
            let _ = task.join();
        }
    }
}

fn spawn_process(
    process_command: ProcessCommand,
    stdout_file: PathBuf,
    output: Output,
    policy: Cancellation,
    timeout: Option<Duration>,
) -> Job {
    // Only one terminal receipt uses this channel; logs have a separate bounded ring.
    let (tx, rx) = mpsc::sync_channel(1);
    let logs = Arc::new(Mutex::new(PendingLogs::default()));
    let worker_logs = logs.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let supervisor = thread::spawn(move || {
        let result = (|| -> Result<_> {
            let mut input = None;
            let mut cmd = match process_command {
                ProcessCommand::Ready(cmd) => cmd,
                ProcessCommand::WithInput(prepare) => {
                    if worker_cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    let (cmd, bytes) = prepare()?;
                    if worker_cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    input = Some(bytes);
                    cmd
                }
                ProcessCommand::Deferred(prepare) => {
                    if worker_cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    let cmd = prepare();
                    if worker_cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    cmd?
                }
            };
            let stdout = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stdout_file)?;
            let mut stderr_file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(stdout_file.with_file_name("tool.log"))?;
            let mut process = cmd
                .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
                .stdout(stdout)
                .stderr(Stdio::piped())
                .spawn()?;
            let writer = input.map(|bytes| {
                let stdin = process.stdin.take();
                thread::spawn(move || -> Result<()> {
                    use std::io::Write as _;
                    stdin.context("工具输入管道不可用")?.write_all(&bytes)?;
                    Ok(())
                })
            });
            let stderr = process.stderr.take().context("日志管道不可用")?;
            let drain = thread::spawn(move || {
                use std::io::Write as _;
                let mut reader = BufReader::new(stderr);
                let mut raw = Vec::with_capacity(RAW_LINE_BYTES);
                while let Ok(Some(truncated)) = bounded_line(&mut reader, &mut raw) {
                    let mut clean = dtnext_log::sanitize(&String::from_utf8_lossy(&raw));
                    if truncated {
                        clean.push_str(" …[超长日志行已截断]");
                    }
                    let _ = stderr_file
                        .write_all(clean.as_bytes())
                        .and_then(|_| stderr_file.write_all(b"\n"));
                    worker_logs.lock().unwrap_or_else(|p| p.into_inner())
                        .push(clean.trim_end().chars().take(1800).collect());
                }
            });
            let started = Instant::now();
            let mut timed_out = false;
            let status = loop {
                if let Some(status) = process.try_wait()? {
                    break Some(status);
                }
                if timeout.is_some_and(|limit| started.elapsed() >= limit) {
                    // Only bounded read-only tools opt in; never interrupt a state mutation.
                    if let Err(error) = process.kill() {
                        if process.try_wait()?.is_none() {
                            return Err(error).context("读取超时，无法停止本次读取进程");
                        }
                    }
                    process.wait()?;
                    timed_out = true;
                    break None;
                }
                if worker_cancel.load(Ordering::Relaxed) {
                    #[cfg(windows)]
                    {
                        let taskkill = PathBuf::from(
                            std::env::var_os("SystemRoot").context("SystemRoot 缺失")?,
                        )
                        .join("System32/taskkill.exe");
                        let success = command(&taskkill, Path::new("."))
                            .args(["/pid", &process.id().to_string(), "/t", "/f"])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()?
                            .success();
                        if !success && process.try_wait()?.is_none() {
                            bail!("无法取消工具进程");
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        process.kill()?;
                    }
                    process.wait()?;
                    break None;
                }
                thread::sleep(Duration::from_millis(120));
            };
            let _ = drain.join();
            if let Some(writer) = writer {
                let result = writer.join();
                if status.is_some_and(|s| s.success()) {
                    result.map_err(|_| anyhow::anyhow!("工具输入线程异常"))??;
                }
            }
            if timed_out {
                anyhow::bail!("读取超时；请确认本机服务已就绪，再点「刷新存档」。");
            }
            Ok(status.map(|status| (status, output.load(&stdout_file))))
        })();
        let _ = tx.send(match result {
            Ok(Some(status)) => Event::Finished(Ok(status)),
            Ok(None) => Event::Cancelled,
            Err(e) => Event::Finished(Err(e)),
        });
    });
    Job {
        rx,
        logs,
        cancel,
        supervisor: Some(supervisor),
        policy,
    }
}
