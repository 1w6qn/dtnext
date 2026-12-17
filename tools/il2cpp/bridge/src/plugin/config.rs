//! Cached plugin settings; disk writes occur only on explicit edits.
use super::config_schema::{self as schema, BATTLE_CHILDREN, FORMAT, GROUPS};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
static LOG_MASK: AtomicUsize = AtomicUsize::new(31);

fn render_group(fields: &[schema::Field], render: impl Fn(&schema::Field) -> Value) -> Value {
    Value::Object(fields.iter().map(|f| (f.key.into(), render(f))).collect())
}

fn assemble(render: impl Fn(&schema::Field) -> Value, hotkeys: Value) -> Value {
    let mut out = json!({"version":FORMAT,"plugins":{},"ui":{},"hotkeys":hotkeys});
    for &(id, fields) in GROUPS {
        let values = render_group(fields, &render);
        if id == "ui" {
            out["ui"] = values;
        } else {
            out["plugins"][id] = values;
        }
    }
    out
}

fn group_defaults(id: &str) -> Option<Value> {
    if id == "hotkeys" {
        return Some(super::hotkeys::defaults());
    }
    let (_, fields) = GROUPS.iter().find(|(group, _)| *group == id)?;
    Some(render_group(fields, schema::Field::default))
}

pub fn defaults() -> Value {
    assemble(schema::Field::default, super::hotkeys::defaults())
}

pub fn describe_schema() -> Value {
    let hotkeys=Value::Object(super::hotkeys::DEFINITIONS.iter().map(|&(key,default,_)|(
        key.into(),json!({"type":"hotkey","default":default,"required":super::hotkeys::required(key)})
    )).collect());
    let mut rules = assemble(schema::Field::describe, hotkeys);
    let sources = crate::lua_sources::LUA_SOURCES;
    rules["reloadPolicies"] = Value::Object(
        sources
            .iter()
            .filter_map(|source| {
                let policy = source.reload_policy()?;
                Some((source.name.to_owned(), json!(policy)))
            })
            .collect(),
    );
    rules["moduleOwners"] = Value::Object(
        sources
            .iter()
            .map(|source| (source.name.to_owned(), json!(source.owner())))
            .collect(),
    );
    rules["battleChildren"] = BATTLE_CHILDREN
        .iter()
        .map(|&(id, key)| json!({"id": id, "enabledKey": key}))
        .collect();
    rules
}

fn normalize(id: &str, key: &str, value: &Value) -> Result<Value> {
    if id == "hotkeys" {
        return super::hotkeys::normalize(key, value);
    }
    if schema::field(id, key).is_some_and(|f| f.accepts(value)) {
        Ok(value.clone())
    } else {
        bail!("无效配置：{id}.{key}")
    }
}

fn section<'a>(data: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    if id == "ui" || id == "hotkeys" {
        data.get_mut(id)
    } else {
        data.get_mut("plugins")?.get_mut(id)
    }
}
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
                .and_then(merge)
            {
                Ok(data) => (data, None),
                Err(e) => (
                    defaults(),
                    Some(format!("配置读取失败，使用默认值（原文件保留）：{e:#}")),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (defaults(), None),
            Err(e) => (defaults(), Some(format!("配置读取失败：{e}"))),
        };
        Self { path, data, error }
    }
    fn commit(&mut self, candidate: Value) -> Result<Value> {
        atomic_write(&self.path, &serde_json::to_vec_pretty(&candidate)?)?;
        self.data = candidate;
        self.error = None;
        Ok(self.data.clone())
    }
    fn set(&mut self, id: &str, key: &str, value: Value) -> Result<Value> {
        let value = normalize(id, key, &value)?;
        let mut candidate = self.data.clone();
        section(&mut candidate, id).context("未知插件")?[key] = value;
        super::hotkeys::validate(&candidate["hotkeys"])?;
        self.commit(candidate)
    }
    fn reset(&mut self, id: &str) -> Result<Value> {
        let mut candidate = self.data.clone();
        *section(&mut candidate, id).context("未知插件")? =
            group_defaults(id).context("未知插件")?;
        if id == "battle" {
            for &(child, _) in BATTLE_CHILDREN {
                *section(&mut candidate, child).context("未知战斗子模块")? =
                    group_defaults(child).context("缺少战斗子模块默认配置")?;
            }
        }
        self.commit(candidate)
    }
}
pub fn check_file(path: &Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let raw =
        dtnext_plugins::catalog::read_limited(file, 1024 * 1024).map_err(anyhow::Error::msg)?;
    merge(dtnext_json::from_slice(&raw).context("配置不是有效 JSON")?)
}

fn merge(input: Value) -> Result<Value> {
    if input["version"] != FORMAT {
        bail!("不支持的配置版本");
    }
    let mut out = defaults();
    for id in GROUPS.iter().map(|(id, _)| *id).chain(["hotkeys"]) {
        let source = if id == "ui" || id == "hotkeys" {
            &input[id]
        } else {
            &input["plugins"][id]
        };
        if source.is_null() {
            continue;
        }
        for (key, value) in source.as_object().context("配置分组必须是对象")? {
            section(&mut out, id).unwrap()[key] = normalize(id, key, value)?;
        }
    }
    super::hotkeys::preserve_existing(&mut out["hotkeys"], &input["hotkeys"]);
    super::hotkeys::validate(&out["hotkeys"])?;
    Ok(out)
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
fn store() -> &'static Mutex<Store> {
    STORE.get_or_init(|| {
        #[cfg(target_os = "android")]
        let path = crate::android::data_dir().join("dtnext-plugins.json");
        #[cfg(not(target_os = "android"))]
        let path = std::env::var_os("DTNEXT_PLUGIN_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .unwrap_or_default()
                    .with_file_name("dtnext-plugins.json")
            });
        let mut s = Store::load(path);
        if std::env::var_os("DTNEXT_STANDALONE").is_some() && !s.path.exists() {
            s.data["plugins"]["unity-log"]["level"] = "info".into();
        }
        if !s.path.exists() {
            for (env, id) in [
                ("DTNEXT_ENEMY_HP", "enemy-hp"),
                ("DTNEXT_FRIEND_LOGIN_TIME", "friend-login-time"),
            ] {
                if std::env::var(env).is_ok_and(|v| v == "0") {
                    s.data["plugins"][id]["enabled"] = false.into();
                }
            }
        }
        update_mask(&s.data);
        super::hotkeys::configure(&s.data["hotkeys"]);
        Mutex::new(s)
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
    let data = store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .set(id, key, value)?;
    update_mask(&data);
    if id == "hotkeys" {
        super::hotkeys::configure(&data["hotkeys"]);
    }
    Ok(data)
}
pub fn reset(id: &str) -> Result<Value> {
    let data = store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .reset(id)?;
    update_mask(&data);
    if id == "hotkeys" {
        super::hotkeys::configure(&data["hotkeys"]);
    }
    Ok(data)
}
