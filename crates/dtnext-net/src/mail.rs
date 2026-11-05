//! 邮件库存储（reactor 侧）：加载/落盘 dtnext-mail 的纯状态。
//!
//! 与 SocialStore 同构：一把互斥锁包住整份状态，每次变更后原子写回（同目录 tmp + rename），
//! 崩溃最多丢最后一次成功写入之后的变更。路径由配置 mail_path 指定（缺省 data/mails.json）。
//!
//! 种子模板（mail_seed_file）在启动时读入内存：某账号首次访问邮件时按模板生成欢迎邮件/
//! 活动邮件；已存在的账号（哪怕空邮箱）不会重复发。种子文件形状见 dtnext_mail::MailSeed。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dtnext_mail::{MailSeed, MailState, MailTemplate};

pub struct MailStore {
    path: PathBuf,
    seed: Vec<MailTemplate>,
    inner: Mutex<MailState>,
}

impl MailStore {
    /// 打开（或创建）邮件库文件。文件损坏属配置/磁盘问题，启动即失败而不是静默重置。
    pub fn open(path: impl AsRef<Path>, seed_path: Option<&str>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let seed = match seed_path {
            Some(file) => load_seed(file)?,
            None => Vec::new(),
        };
        let state = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("parse mail state {}: {err}", path.display()),
                )
            })?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => MailState::default(),
            Err(err) => return Err(err),
        };
        Ok(Self { path, seed, inner: Mutex::new(state) })
    }

    /// 种子模板数量（启动日志用）。
    pub fn seed_len(&self) -> usize {
        self.seed.len()
    }

    /// 取种子模板（首次访问某账号时写入邮箱）。
    pub fn seed(&self) -> &[MailTemplate] {
        &self.seed
    }

    /// 只读访问（不要在闭包里 await）。
    pub fn read<R>(&self, f: impl FnOnce(&MailState) -> R) -> R {
        let guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// 读写访问：闭包返回后立刻落盘（失败只记日志，内存变更保留）。
    pub fn update<R>(&self, f: impl FnOnce(&mut MailState) -> R) -> R {
        let mut guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let out = f(&mut guard);
        if let Err(err) = persist(&self.path, &guard) {
            tracing::warn!(path = %self.path.display(), error = %err, "persist mail state failed");
        }
        out
    }
}

fn load_seed(file: &str) -> std::io::Result<Vec<MailTemplate>> {
    let bytes = std::fs::read(file).map_err(|err| {
        std::io::Error::new(
            err.kind(),
            format!("open mail seed {file}: {err}"),
        )
    })?;
    if let Ok(seed) = serde_json::from_slice::<MailSeed>(&bytes) {
        return Ok(seed.mails);
    }
    serde_json::from_slice::<Vec<MailTemplate>>(&bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("parse mail seed {file}: {err}"),
        )
    })
}

fn persist(path: &Path, state: &MailState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, path)
}
