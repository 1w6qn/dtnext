use crate::{sanitize, Config};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(crate) enum Message {
    Line(Vec<u8>),
    Flush(mpsc::Sender<Result<(), String>>),
    Stop,
}

pub(crate) struct FileSink {
    pub sender: SyncSender<Message>,
    pub dropped: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

struct RotatingFile {
    file: Option<File>,
    _lease: File,
    path: PathBuf,
    bytes: u64,
    limit: u64,
    keep: usize,
    retry_rotation: Option<Instant>,
}

fn checked_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    #[cfg(windows)]
    fn allowed(path: &Path) -> bool {
        use std::path::{Component, Prefix};
        matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(d) | Prefix::VerbatimDisk(d) if d.to_ascii_uppercase() >= b'D'))
    }
    #[cfg(windows)]
    {
        if !allowed(&absolute) { return Err(crate::config::invalid("log files require a non-C local drive")); }
        // Resolve the nearest existing ancestor before creating directories:
        // a D: junction must not redirect log writes into C:.
        let ancestor = absolute.ancestors().find(|p| p.exists()).ok_or_else(|| crate::config::invalid("log path has no existing ancestor"))?;
        if !allowed(&ancestor.canonicalize()?) { return Err(crate::config::invalid("log path resolves outside non-C local drives")); }
    }
    if let Some(parent) = absolute.parent() { fs::create_dir_all(parent)?; }
    if absolute.exists() { absolute.canonicalize() }
    else {
        let parent = absolute.parent().ok_or_else(|| crate::config::invalid("invalid log file path"))?;
        Ok(parent.canonicalize()?.join(absolute.file_name().ok_or_else(|| crate::config::invalid("invalid log file name"))?))
    }
}

impl RotatingFile {
    fn open(config: &Config, path: &Path) -> io::Result<Self> {
        let path = checked_path(path)?;
        let mut lock = path.as_os_str().to_owned();
        lock.push(".lock");
        let lease = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(PathBuf::from(lock))?;
        fs2::FileExt::try_lock_exclusive(&lease)
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "log file already has a writer"))?;
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let bytes = file.metadata()?.len();
        Ok(Self { file: Some(file), _lease: lease, path, bytes, limit: config.rotate_bytes, keep: config.keep_files, retry_rotation: None })
    }

    fn archive(&self, index: usize) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".{index}"));
        name.into()
    }

    fn reopen(&mut self) -> io::Result<()> {
        if self.file.is_none() {
            let file = OpenOptions::new().create(true).append(true).open(&self.path)?;
            self.bytes = file.metadata()?.len();
            self.file = Some(file);
        }
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Keep the open handle if flush fails; a later write/flush can recover.
        self.flush()?;
        self.file.take();
        let result = (|| {
            let oldest = self.archive(self.keep);
            if oldest.exists() { fs::remove_file(oldest)?; }
            for index in (1..self.keep).rev() {
                let from = self.archive(index);
                if from.exists() { fs::rename(from, self.archive(index + 1))?; }
            }
            // Never unlink the active file. A failed rename remains appendable.
            fs::rename(&self.path, self.archive(1))
        })();
        self.reopen()?;
        result
    }

    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        self.reopen()?;
        if self.bytes > 0 && self.bytes.saturating_add(line.len() as u64) > self.limit
            && self.retry_rotation.map_or(true, |deadline| Instant::now() >= deadline)
        {
            match self.rotate() {
                Ok(()) => self.retry_rotation = None,
                Err(error) => {
                    eprintln!("WARN dtnext-log: rotation deferred; active log retained: {}", sanitize(&error.to_string()));
                    self.retry_rotation = Some(Instant::now() + Duration::from_secs(30));
                    // Rotation failure does not discard an otherwise writable
                    // record. If reopening failed, retry it on the next write.
                    self.reopen()?;
                }
            }
        }
        let file = self.file.as_mut().ok_or_else(|| io::Error::other("log file unavailable"))?;
        if let Err(error) = file.write_all(line) {
            self.file.take();
            return Err(error);
        }
        self.bytes += line.len() as u64;
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.reopen()?;
        self.file.as_mut().unwrap().flush()
    }
}

impl FileSink {
    pub fn new(config: &Config, path: &Path) -> io::Result<Self> {
        let file = RotatingFile::open(config, path)?;
        let (sender, receiver) = mpsc::sync_channel(config.queue_capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let count = dropped.clone();
        let thread = thread::Builder::new().name("dtnext-log".into())
            .spawn(move || worker(file, receiver, count))?;
        Ok(Self { sender, dropped, thread: Some(thread) })
    }

    pub fn flush(&self) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.sender.send(Message::Flush(tx)).map_err(|_| io::Error::other("log writer stopped"))?;
        rx.recv().map_err(|_| io::Error::other("log writer stopped"))?
            .map_err(io::Error::other)
    }
}

impl Drop for FileSink {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Stop);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

fn worker(mut file: RotatingFile, receiver: Receiver<Message>, dropped: Arc<AtomicU64>) {
    let mut last_error: Option<String> = None;
    let mut reported = 0;
    let mut last_report = Instant::now() - Duration::from_secs(30);
    loop {
        let message = receiver.recv_timeout(Duration::from_millis(250));
        let stopping = matches!(message, Ok(Message::Stop) | Err(mpsc::RecvTimeoutError::Disconnected));
        let was_line = matches!(message, Ok(Message::Line(_)));
        let outcome = match message {
            Ok(Message::Line(line)) => file.write(&line),
            Ok(Message::Flush(reply)) => {
                let result = file.flush().map_err(|error| sanitize(&error.to_string()));
                if result.is_ok() { last_error = None; }
                let _ = reply.send(result);
                continue;
            }
            _ => file.flush(),
        };
        if let Err(error) = outcome {
            if was_line { dropped.fetch_add(1, Ordering::Relaxed); }
            if last_error.is_none() {
                let message = sanitize(&error.to_string());
                eprintln!("ERROR dtnext-log: file logging failed: {message}");
                last_error = Some(message);
            }
        }
        let count = dropped.load(Ordering::Relaxed);
        if count > reported && (stopping || last_report.elapsed() >= Duration::from_secs(1)) {
            eprintln!("WARN dtnext-log: {count} file log records lost (queue overflow or I/O failure)");
            reported = count;
            last_report = Instant::now();
        }
        if stopping { break; }
    }
}

/// Synchronous sink for an injected library: no process-wide subscriber and no
/// logging thread that could outlive the loaded library.
pub struct Appender {
    file: RotatingFile,
    component: String,
    format: crate::Format,
}

impl Appender {
    pub fn new(config: &Config, component: &str) -> io::Result<Self> {
        config.validate()?;
        let path = config.file.as_deref().ok_or_else(|| crate::config::invalid("native log file required"))?;
        Ok(Self { file: RotatingFile::open(config, path)?, component: sanitize(component), format: config.format })
    }

    pub fn write(&mut self, level: crate::Level, target: &str, message: &str) -> io::Result<()> {
        let record = crate::Record {
            timestamp: crate::runtime::timestamp(), level,
            component: self.component.clone(), target: sanitize(target), message: sanitize(message),
            fields: Default::default(), spans: Vec::new(),
        };
        let mut line = match self.format {
            crate::Format::Text => record.text(),
            crate::Format::Json => serde_json::to_string(&record).map_err(io::Error::other)?,
        };
        line.push('\n');
        self.file.write(line.as_bytes())?;
        self.file.flush()
    }
}