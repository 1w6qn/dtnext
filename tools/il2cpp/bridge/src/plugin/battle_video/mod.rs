//! Video I/O runs off the Unity thread. Closing the sender drains even a full queue.
mod avi;
use anyhow::{Context, Result, bail, ensure};
use avi::{Avi, FPS, MAX_SLOTS, validate_frame};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::BufWriter,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Duration,
};

const QUEUE_CAPACITY: usize = 8;

#[derive(Default)]
struct State {
    id: u64,
    tx: Option<mpsc::SyncSender<(u32, Vec<u8>)>>,
    active: bool,
    path: Option<PathBuf>,
    frames: u32,
    queued: usize,
    dropped: u32,
    capped: bool,
    error: Option<String>,
}
type Shared = Arc<Mutex<State>>;
static VIDEO: OnceLock<Shared> = OnceLock::new();
fn shared() -> &'static Shared {
    VIDEO.get_or_init(Default::default)
}
fn lock(state: &Shared) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}
fn path_check(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && !path
                .components()
                .any(|part| matches!(part, Component::ParentDir)),
        "视频导出目录必须为本机绝对路径"
    );
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(),Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(letter) if !letter.eq_ignore_ascii_case(&b'C'))),
        "视频导出需要非 C 盘的本机目录"
    );
    Ok(())
}
fn normal_path(path: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(plain) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        return Path::new(plain);
    }
    path
}
pub fn open(width: u16, height: u16) -> Result<Value> {
    let dir = super::recording::directory().join("battle-videos");
    open_at(dir, width, height)
}
fn open_at(dir: PathBuf, width: u16, height: u16) -> Result<Value> {
    ensure!(
        (16..=960).contains(&width)
            && (16..=540).contains(&height)
            && width % 2 == 0
            && height % 2 == 0,
        "视频分辨率不支持"
    );
    path_check(&dir)?;
    let shared = shared();
    let mut state = lock(shared);
    ensure!(!state.active, "上一段视频仍在录制或导出");
    let id = super::recording::now_ms().max(state.id + 1);
    let (tx, rx) = mpsc::sync_channel(QUEUE_CAPACITY);
    let copy = shared.clone();
    let job = dir.join(format!("battle-{}-{id}", std::process::id()));
    std::thread::Builder::new()
        .name("dtnext-battle-video".into())
        .spawn(move || {
            let result = record(&copy, &job, width, height, rx);
            let mut state = lock(&copy);
            state.tx = None;
            state.active = false;
            state.queued = 0;
            match result {
                Ok(path) => state.path = Some(path),
                Err(e) => state.error = Some(format!("{e:#}")),
            }
        })?;
    *state = State {
        id,
        tx: Some(tx),
        active: true,
        ..Default::default()
    };
    Ok(json!({"id":id,"fps":FPS,"maxSlots":MAX_SLOTS,"preflight":true}))
}

fn record(
    shared: &Shared,
    job: &Path,
    width: u16,
    height: u16,
    rx: mpsc::Receiver<(u32, Vec<u8>)>,
) -> Result<PathBuf> {
    let parent = job.parent().context("视频目录缺失")?;
    let ancestor = parent
        .ancestors()
        .find(|p| p.exists())
        .context("视频磁盘不可用")?;
    path_check(normal_path(&fs::canonicalize(ancestor)?))?;
    fs::create_dir_all(parent)?;
    let actual = fs::canonicalize(parent)?;
    path_check(normal_path(&actual))?;
    let job = actual.join(job.file_name().context("视频会话名称缺失")?);
    fs::create_dir(&job)?;
    let partial = job.join("battle.avi.part");
    let final_path = job.join("battle.avi");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)?;
    let mut avi = Avi::new(BufWriter::with_capacity(256 * 1024, file), width, height)?;
    let mut last: Option<(u32, Vec<u8>)> = None;
    let mut capped = false;
    while let Ok((slot, jpeg)) = rx.recv_timeout(Duration::from_secs(12)) {
        {
            let mut state = lock(shared);
            state.queued = state.queued.saturating_sub(1);
        }
        if let Some((previous, frame)) = &last {
            if slot <= *previous {
                continue;
            }
            // Brief capture gaps retain timing. Do not fill long minimization/menu gaps.
            let missing = (slot - previous - 1).min(FPS * 2);
            for _ in 0..missing {
                if !avi.push(frame)? {
                    capped = true;
                    break;
                }
            }
        }
        if capped || !avi.push(&jpeg)? {
            capped = true;
            break;
        }
        last = Some((slot, jpeg));
        lock(shared).frames = avi.frames();
    }
    if avi.frames() == 0 {
        drop(avi);
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_dir(&job);
        bail!("没有录到图像，未生成视频");
    }
    lock(shared).capped = capped;
    avi.finish()?.into_inner()?.sync_all()?;
    ensure!(!final_path.exists(), "视频文件已存在，不覆盖");
    fs::rename(&partial, &final_path)?;
    Ok(normal_path(&final_path).to_owned())
}

// Advisory only: frame() still enforces the bounded channel if another producer wins the race.
pub fn ready(id: u64) -> Result<Value> {
    let mut state = lock(shared());
    ensure!(state.id == id, "视频会话已改变");
    ensure!(state.tx.is_some(), "视频会话已结束");
    let ready = state.queued < QUEUE_CAPACITY;
    if !ready {
        state.dropped = state.dropped.saturating_add(1);
    }
    Ok(ready.into())
}

pub fn frame(id: u64, slot: u32, jpeg: &[u8]) -> Result<Value> {
    validate_frame(jpeg)?;
    ensure!(slot < MAX_SLOTS, "视频达到最长时间");
    let mut s = lock(shared());
    ensure!(s.id == id, "视频会话已改变");
    ensure!(s.tx.is_some(), "视频会话已结束");
    if s.queued >= QUEUE_CAPACITY {
        s.dropped = s.dropped.saturating_add(1);
        return Ok(false.into());
    }
    let tx = s.tx.as_ref().expect("video sender was checked");
    match tx.try_send((slot, jpeg.to_vec())) {
        Ok(()) => {
            s.queued += 1;
            Ok(true.into())
        },
        Err(mpsc::TrySendError::Full(_)) => {
            s.dropped = s.dropped.saturating_add(1);
            Ok(false.into())
        }
        Err(mpsc::TrySendError::Disconnected(_)) => bail!("视频写入已结束"),
    }
}
pub fn close(id: u64) -> Result<Value> {
    let mut s = lock(shared());
    ensure!(s.id == id, "视频会话已改变");
    s.tx = None;
    Ok(true.into())
}
pub fn status() -> Value {
    let s = lock(shared());
    json!({"id":s.id,"active":s.active,"closing":s.active&&s.tx.is_none(),"frames":s.frames,
        "path":s.path.as_ref().map(|p| p.to_string_lossy()),"dropped":s.dropped,"queued":s.queued,"queueCapacity":QUEUE_CAPACITY,"capped":s.capped,"error":s.error})
}
pub fn close_active() {
    if let Some(s) = VIDEO.get() {
        lock(s).tx = None;
    }
}
