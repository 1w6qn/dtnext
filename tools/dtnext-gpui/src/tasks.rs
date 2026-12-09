use crate::{
    Page,
    backend::command,
    reports::{Output, Report},
};
#[cfg(windows)]
use anyhow::bail;
use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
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
    pub command: Command,
    directory: PathBuf,
    output: Output,
    cancellation: Cancellation,
    timeout: Option<Duration>,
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
            command,
            directory,
            output: Output::Json(report),
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }

    pub fn mutation(command: Command, directory: PathBuf) -> Self {
        Self {
            command,
            directory,
            output: Output::Json(Report::Preview),
            cancellation: Cancellation::WaitForReceipt,
            timeout: None,
        }
    }

    pub fn build(command: Command, directory: PathBuf) -> Self {
        Self {
            command,
            directory,
            output: Output::BuildLog,
            cancellation: Cancellation::Allowed,
            timeout: None,
        }
    }
}

struct Running {
    job: Job,
    path: PathBuf,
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
        path: PathBuf,
        status: ExitStatus,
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
        let job = spawn_process(spec.command, path.clone(), spec.cancellation, spec.timeout);
        self.running = Some(Running {
            job,
            path,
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
        let Some(task) = &self.running else {
            return Update::Pending;
        };
        let mut update = Update::Pending;
        for _ in 0..32 {
            let event = match task.job.rx.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Finished(Err(anyhow::anyhow!("工具任务提前退出")))
                }
            };
            match event {
                Event::Line(line) => {
                    if let Some(phase) = line.strip_prefix("DTNEXT-PHASE ") {
                        self.status = phase.to_owned();
                    }
                    if self.lines.len() >= 80 {
                        self.lines.remove(0);
                    }
                    self.lines.push(line);
                    update = Update::Changed;
                }
                Event::Finished(Ok(status)) => {
                    dtnext_log::info!(success = status.success(), code = status.code(), "tool task finished");
                    let task = self.running.take().expect("polled task");
                    return Update::Complete {
                        output: task.output,
                        path: task.path,
                        status,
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
        update
    }
}

enum Event {
    Line(String),
    Finished(Result<ExitStatus>),
    Cancelled,
}
struct Job {
    rx: mpsc::Receiver<Event>,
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
    mut cmd: Command,
    stdout_file: PathBuf,
    policy: Cancellation,
    timeout: Option<Duration>,
) -> Job {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let supervisor = thread::spawn(move || {
        let result = (|| -> Result<_> {
            let stdout = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stdout_file)?;
            let mut stderr_file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(stdout_file.with_file_name("tool.log"))?;
            let mut process = cmd
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(Stdio::piped())
                .spawn()?;
            let stderr = process.stderr.take().context("日志管道不可用")?;
            let logger = tx.clone();
            let drain = thread::spawn(move || {
                for raw in BufReader::new(stderr)
                    .split(b'\n')
                    .map_while(std::result::Result::ok)
                {
                    use std::io::Write as _;
                    let clean = dtnext_log::sanitize(&String::from_utf8_lossy(&raw));
                    let _ = stderr_file
                        .write_all(clean.as_bytes())
                        .and_then(|_| stderr_file.write_all(b"\n"));
                    let msg = clean;
                    if logger
                        .send(Event::Line(msg.trim_end().chars().take(1800).collect()))
                        .is_err()
                    {
                        break;
                    }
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
            if timed_out {
                anyhow::bail!("读取超时；请确认本机服务已就绪，再点「刷新存档」。");
            }
            Ok(status)
        })();
        let _ = tx.send(match result {
            Ok(Some(status)) => Event::Finished(Ok(status)),
            Ok(None) => Event::Cancelled,
            Err(e) => Event::Finished(Err(e)),
        });
    });
    Job {
        rx,
        cancel,
        supervisor: Some(supervisor),
        policy,
    }
}
