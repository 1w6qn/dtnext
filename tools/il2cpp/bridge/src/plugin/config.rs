mod schema;

use super::hotkeys;
use anyhow::{Context, Result};
pub use schema::{defaults, describe_schema};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
static LOG_MASK: AtomicUsize = AtomicUsize::new(31);

struct Store {
    path: PathBuf,
    data: Value,
    error: Option<String>,
}

impl Store {
    fn load(path: PathBuf) -> Self {
        let (data, error) = match std::fs::read_to_string(&path) {
            Ok(text) => match dtnext_json::from_str::<Value>(&text)
                .context("配置不是有效 JSON")
                .and_then(schema::merge)
            {
                Ok(data) => (data, None),
                Err(e) => (
                    defaults(),
                    Some(format!("配置读取失败，使用默认值（原文件保留）：{e:#}")),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (initial_settings(), None),
            Err(e) => (defaults(), Some(format!("配置读取失败：{e}"))),
        };
        Self { path, data, error }
    }

    fn apply(&mut self, id: &str, edit: impl FnOnce(&mut Value) -> Result<()>) -> Result<Value> {
        let mut candidate = self.data.clone();
        edit(&mut candidate)?;
        atomic_write(&self.path, &serde_json::to_vec_pretty(&candidate)?)?;
        self.data = candidate;
        self.error = None;
        // 持锁发布，避免较早的编辑在下一次提交后覆盖运行中的设置。
        match id {
            "unity-log" => update_mask(&self.data),
            "hotkeys" => hotkeys::configure(&self.data["hotkeys"]),
            _ => {}
        }
        Ok(self.data.clone())
    }
}

pub fn check_file(path: &Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let raw =
        dtnext_plugins::catalog::read_limited(file, 1024 * 1024).map_err(anyhow::Error::msg)?;
    schema::merge(dtnext_json::from_slice(&raw).context("配置不是有效 JSON")?)
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "kernel32")]
            extern "system" {
                fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
            }
            let wide = |p: &Path| {
                p.as_os_str()
                    .encode_wide()
                    .chain(Some(0))
                    .collect::<Vec<u16>>()
            };
            if unsafe { MoveFileExW(wide(&temp).as_ptr(), wide(path).as_ptr(), 1 | 8) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        #[cfg(not(windows))]
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.with_context(|| format!("保存配置失败：{}", path.display()))
}

fn config_path() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        crate::android::data_dir().join("dtnext-plugins.json")
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::var_os("DTNEXT_PLUGIN_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .unwrap_or_default()
                    .with_file_name("dtnext-plugins.json")
            })
    }
}

fn initial_settings() -> Value {
    let mut data = defaults();
    if std::env::var_os("DTNEXT_STANDALONE").is_some() {
        data["plugins"]["unity-log"]["level"] = "info".into();
    }
    for (env, id) in [
        ("DTNEXT_ENEMY_HP", "enemy-hp"),
        ("DTNEXT_FRIEND_LOGIN_TIME", "friend-login-time"),
    ] {
        if std::env::var(env).is_ok_and(|v| v == "0") {
            data["plugins"][id]["enabled"] = false.into();
        }
    }
    data
}

fn store() -> &'static Mutex<Store> {
    STORE.get_or_init(|| {
        let settings = Store::load(config_path());
        update_mask(&settings.data);
        hotkeys::configure(&settings.data["hotkeys"]);
        Mutex::new(settings)
    })
}

#[cfg(windows)]
pub(crate) fn initialize() {
    let _ = store();
}

fn update_mask(data: &Value) {
    let log = &data["plugins"]["unity-log"];
    let mask = if log["enabled"] != true {
        0
    } else {
        match log["level"].as_str() {
            Some("error") => 19,
            Some("info") => 31,
            _ => 23,
        }
    };
    LOG_MASK.store(mask, Ordering::Relaxed);
}

pub fn accepts_log(kind: usize) -> bool {
    kind < 5 && LOG_MASK.load(Ordering::Relaxed) & (1 << kind) != 0
}

pub fn snapshot() -> (Value, Option<String>) {
    let s = store().lock().unwrap_or_else(|p| p.into_inner());
    (s.data.clone(), s.error.clone())
}

pub fn set(id: &str, key: &str, value: Value) -> Result<Value> {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .apply(id, |data| schema::set(data, id, key, &value))
}

pub fn reset(id: &str) -> Result<Value> {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .apply(id, |data| schema::reset(data, id))
}
