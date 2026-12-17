//! Bounded nonblocking producer; all battle recording filesystem I/O is off-thread.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_LINE: usize = 256 * 1024;
const MAX_FILE: u64 = 128 * 1024 * 1024;
const CAPACITY: usize = 512;
static WRITER: OnceLock<Recorder> = OnceLock::new();
static STRONGHOLD: OnceLock<Recorder> = OnceLock::new();
enum Command {
    Open(u64, PathBuf),
    Line(u64, String),
    Close(u64),
}
#[derive(Default)]
struct State {
    id: u64,
    path: PathBuf,
    written: u64,
    dropped: u64,
    error: Option<String>,
    active: bool,
    closing: bool,
}
pub struct Recorder {
    tx: mpsc::SyncSender<Command>,
    state: Arc<Mutex<State>>,
}
impl Recorder {
    fn start() -> Self {
        let (tx, rx) = mpsc::sync_channel(CAPACITY);
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        std::thread::Builder::new()
            .name("dtnext-recordings".into())
            .spawn(move || {
                let mut current: Option<(u64, BufWriter<std::fs::File>, u64, usize)> = None;
                loop {
                    let command = match rx.recv_timeout(Duration::from_secs(1)) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some((id, file, _, pending)) = current.as_mut() {
                                if *pending > 0 {
                                    let result = file.flush();
                                    *pending = 0;
                                    if let Err(e) = result {
                                        set_error(&shared, *id, e.to_string());
                                    }
                                }
                            }
                            continue;
                        }
                        Err(_) => break,
                    };
                    let command_id = match &command {
                        Command::Open(id, _) | Command::Line(id, _) | Command::Close(id) => *id,
                    };
                    let result: Result<()> = (|| {
                        match command {
                            Command::Open(id, path) => {
                                if let Some((old_id, mut f, _, _)) = current.take() {
                                    if let Err(e) = f.flush() {
                                        set_error(&shared, old_id, e.to_string());
                                    }
                                }
                                let file = (|| -> Result<_> {
                                    std::fs::create_dir_all(
                                        path.parent().context("记录目录无效")?,
                                    )?;
                                    Ok(std::fs::OpenOptions::new()
                                        .create_new(true)
                                        .write(true)
                                        .open(&path)?)
                                })();
                                match file {
                                    Ok(file) => current = Some((id, BufWriter::new(file), 0, 0)),
                                    Err(e) => set_error(&shared, id, format!("{e:#}")),
                                }
                            }
                            Command::Line(id, line) => {
                                if let Some((owner, file, size, pending)) =
                                    current.as_mut().filter(|c| c.0 == id)
                                {
                                    if *size + line.len() as u64 + 1 > MAX_FILE {
                                        bail!("单场记录达到 128 MiB 上限");
                                    }
                                    file.write_all(line.as_bytes())?;
                                    file.write_all(b"\n")?;
                                    *size += line.len() as u64 + 1;
                                    *pending += 1;
                                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                                    if s.id == *owner {
                                        s.written += 1;
                                    }
                                    if *pending >= 64 {
                                        file.flush()?;
                                        *pending = 0;
                                    }
                                }
                            }
                            Command::Close(id) => {
                                if current.as_ref().is_some_and(|c| c.0 == id) {
                                    if let Some((_, mut file, _, _)) = current.take() {
                                        file.flush()?;
                                    }
                                }
                                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                                if s.id == id {
                                    s.active = false;
                                }
                            }
                        }
                        Ok(())
                    })();
                    if let Err(e) = result {
                        set_error(&shared, command_id, format!("{e:#}"));
                        current = None;
                    }
                }
                if let Some((_, mut file, _, _)) = current {
                    let _ = file.flush();
                }
            })
            .expect("recording worker");
        Self { tx, state }
    }
    fn send(&self, command: Command) -> Result<()> {
        self.tx.try_send(command).map_err(|e| {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            s.dropped += 1;
            anyhow::anyhow!("记录队列不可用：{e}")
        })
    }
    pub fn open(&self, directory: PathBuf) -> Result<Value> {
        self.open_named(directory, "ark-battle-truth", false)
    }
    pub fn open_stronghold(&self) -> Result<Value> {
        self.open_named(stronghold_directory()?, "ark-stronghold-training", true)
    }
    fn open_named(&self, directory: PathBuf, prefix: &str, exclusive: bool) -> Result<Value> {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if exclusive && s.active {
            bail!("上一份训练记录仍在写入");
        }
        let id = now_ms().max(s.id + 1);
        let path = directory.join(format!(
            "{prefix}-{}-{id}.jsonl",
            std::process::id()
        ));
        self.tx
            .try_send(Command::Open(id, path.clone()))
            .context("记录队列已满")?;
        *s = State {
            id,
            path: path.clone(),
            active: true,
            ..State::default()
        };
        Ok(json!({"id":id,"path":path.display().to_string()}))
    }
    pub fn line(&self, id: u64, line: String) -> Result<()> {
        if line.len() > MAX_LINE || line.contains(['\r', '\n']) {
            bail!("记录行超限或包含换行");
        }
        // Validate shape at the boundary; the caller supplies only battle records.
        if !dtnext_json::from_str::<Value>(&line)?.is_object() {
            bail!("记录必须是 JSON 对象");
        }
        let s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if s.id != id || !s.active || s.closing {
            bail!("记录会话已结束");
        }
        if let Some(error) = &s.error {
            bail!("{error}");
        }
        drop(s);
        self.send(Command::Line(id, line))
    }
    pub fn close(&self, id: u64) -> Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.id != id || state.closing {
            return Ok(());
        }
        match self.tx.try_send(Command::Close(id)) {
            Ok(()) => (),
            Err(mpsc::TrySendError::Full(command)) => {
                // Disabling must still finish a saturated session, without blocking Unity.
                let tx = self.tx.clone();
                let shared = self.state.clone();
                std::thread::Builder::new()
                    .name("dtnext-recording-close".into())
                    .spawn(move || {
                        if let Err(e) = tx.send(command) {
                            set_error(&shared, id, e.to_string());
                        }
                    })?;
            }
            Err(e) => bail!("关闭记录失败：{e}"),
        }
        state.closing = true;
        Ok(())
    }
    pub fn status(&self) -> Value {
        let s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        json!({"id":s.id,"path":s.path.display().to_string(),"written":s.written,"dropped":s.dropped,"error":s.error,"active":s.active})
    }
}
fn set_error(state: &Mutex<State>, id: u64, error: String) {
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    if s.id == id {
        s.error = Some(error);
        s.active = false;
    }
}
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn global() -> &'static Recorder {
    WRITER.get_or_init(Recorder::start)
}
pub fn stronghold() -> &'static Recorder {
    STRONGHOLD.get_or_init(Recorder::start)
}
fn stronghold_directory() -> Result<PathBuf> {
    let path = std::env::var_os("DTNEXT_STRONGHOLD_RECORDING_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| directory().join("stronghold-training"));
    if !path.is_absolute() || path.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        bail!("训练记录目录必须为绝对路径且不能包含上级跳转");
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(letter) if letter.to_ascii_uppercase() != b'C')) {
        bail!("训练记录请指定非 C 盘的本机目录");
    }
    Ok(path)
}
pub fn close_active() {
    for writer in [WRITER.get(), STRONGHOLD.get()].into_iter().flatten() {
        let id = writer.state.lock().unwrap_or_else(|p| p.into_inner()).id;
        let _ = writer.close(id);
    }
}
pub fn directory() -> PathBuf {
    std::env::var_os("DTNEXT_RECORDING_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(target_os = "android")]
            {
                crate::android::data_dir().join("dtnext-recordings")
            }
            #[cfg(not(target_os = "android"))]
            {
                std::env::current_exe()
                    .unwrap_or_default()
                    .with_file_name("dtnext-recordings")
            }
        })
}
