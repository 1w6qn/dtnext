//! Cached plugin settings; disk writes occur only on explicit edits.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
static LOG_MASK: AtomicUsize = AtomicUsize::new(31);
pub fn defaults() -> Value {
    json!({"version":1,"plugins":{
        "unity-log":{"enabled":true,"level":"warning"},
        "local-service":{"enabled":false,"port":8443},
        "stronghold-helper":{"enabled":false,"autoRefresh":true,"refreshMs":1000,"horizonSeconds":120},
        "enemy-hp":{"enabled":true,"fontSize":16,"scanIntervalMs":2000},
        "friend-login-time":{"enabled":true,"showSeconds":true,"dateFormat":"yyyy-MM-dd","scanIntervalMs":2000},
        "frame-rate":{"enabled":false,"targetFps":120,"disableVSync":false},
        "battle":{"enabled":true},
        "battle-tools":{"enabled":false,"showTime":true,"allow3x":false,"allow16x":false},
        "enemy-inspector":{"enabled":false,"showRoute":true,"highlight":true,"refreshMs":100},
        "battle-camera":{"enabled":false,"cameraSpeedPercent":100},
        "battle-truth":{"enabled":false,"snapshots":false,"tickInterval":30,"maxUnits":256},
        "battle-rng":{"enabled":false,"rngStream":"important","rngMode":"double","rngCount":8,
            "rngProbabilityPercent":50,"rngRangeMin":0,"rngRangeMax":100,"rngAdvanceCount":1,"rngAllowEdit":false},
        "maa":{"enabled":true,"copilotEnabled":false,"recruitOverlay":true,"fightTimes":1,"maaIntervalMs":50,
            "maaWaitTimeoutSeconds":300,"maaAutoSquad":true,"maaSquadIndex":4,"maaRunCount":1,
            "fontSize":18,"maxRows":3,"showCandidates":true},
        "battle-training":{"enabled":false,"zeroCost":false,"zeroDeployCount":false,"deployAnywhere":false,
            "zeroCooldown":false,"infiniteCost":false,"noSp":false,"infiniteAmmo":false,"devourEnemies":false,
            "globalRange":false,"airTargeting":false,"trueAoe":false,"unlockCards":false,
            "cloneSupport":false,"allowDuplicates":false,"formationSourceSlot":1,
            "autoSkill":false,"godMode":false,"atkPercent":100,"attackSpeedPercent":100},
        "postprocess":{"enabled":false,"intensity":5,"thresholdTenths":6},
        "network-monitor":{"enabled":false,"captureBodies":false,"captureTcp":true,"captureHgsdk":true,
            "captureTcpPayloads":false,"capacity":200,"bodyLimitKb":16}
    },"ui":{"refreshIntervalMs":250,"scalePercent":100,"opacityPercent":100,"logLimit":100,"openHome":true},
      "hotkeys":super::hotkeys::defaults()})
}
fn valid(id: &str, key: &str, value: &Value) -> bool {
    if id == "hotkeys" {
        return super::hotkeys::normalize(key, value).is_ok();
    }
    let number = |min, max, step| {
        value
            .as_i64()
            .is_some_and(|n| n >= min && n <= max && (n - min) % step == 0)
    };
    match (id, key) {
        (
            "unity-log" | "enemy-hp" | "friend-login-time" | "frame-rate" | "battle"
            | "battle-tools" | "enemy-inspector" | "battle-truth" | "postprocess"
            | "network-monitor" | "battle-training" | "battle-rng"
            | "maa" | "battle-camera" | "local-service" | "stronghold-helper",
            "enabled",
        ) => value.is_boolean(),
        ("local-service", "port") => number(1024, 65535, 1),
        ("stronghold-helper", "autoRefresh") => value.is_boolean(),
        ("stronghold-helper", "refreshMs") => number(500, 5000, 500),
        ("stronghold-helper", "horizonSeconds") => number(30, 300, 30),
        ("frame-rate", "targetFps") => number(30, 360, 30),
        ("frame-rate", "disableVSync")
        | ("battle-rng", "rngAllowEdit")
        | ("maa", "maaAutoSquad" | "copilotEnabled" | "recruitOverlay" | "showCandidates")
        | ("battle-tools", "showTime" | "allow3x" | "allow16x")
        | ("enemy-inspector", "showRoute" | "highlight")
        | ("battle-truth", "snapshots")
        | (
            "network-monitor",
            "captureBodies" | "captureTcp" | "captureTcpPayloads" | "captureHgsdk",
        ) => value.is_boolean(),
        (
            "battle-training",
            "zeroCost" | "zeroDeployCount" | "deployAnywhere" | "zeroCooldown" | "infiniteCost"
            | "noSp" | "infiniteAmmo" | "devourEnemies" | "globalRange" | "airTargeting"
            | "trueAoe" | "unlockCards" | "cloneSupport" | "allowDuplicates" | "autoSkill"
            | "godMode",
        ) => value.is_boolean(),
        ("battle-training", "atkPercent" | "attackSpeedPercent") => number(100, 1000, 50),
        ("network-monitor", "capacity") => number(20, 500, 20),
        ("battle-rng", "rngStream") => matches!(value.as_str(), Some("important" | "trivial")),
        ("battle-rng", "rngMode") => {
            matches!(value.as_str(), Some("double" | "value" | "dice" | "range"))
        }
        ("battle-rng", "rngCount") => number(1, 12, 1),
        ("battle-rng", "rngProbabilityPercent") => number(0, 100, 1),
        ("battle-rng", "rngRangeMin" | "rngRangeMax") => {
            number(i32::MIN as i64, i32::MAX as i64, 1)
        }
        ("battle-rng", "rngAdvanceCount") => number(1, 10000, 1),
        ("maa", "maaIntervalMs") => number(25, 250, 25),
        ("maa", "maaWaitTimeoutSeconds") => number(0, 3600, 30),
        ("maa", "maaSquadIndex") => number(1, 4, 1),
        ("maa", "fightTimes") => number(1, 99, 1),
        ("maa", "maaRunCount") => number(1, 999, 1),
        ("battle-training", "formationSourceSlot") => number(1, 12, 1),
        ("network-monitor", "bodyLimitKb") => number(1, 64, 1),
        ("maa", "fontSize") => number(12, 22, 2),
        ("maa", "maxRows") => number(1, 4, 1),
        ("enemy-inspector", "refreshMs") => number(50, 500, 50),
        ("battle-camera", "cameraSpeedPercent") => number(25, 300, 25),
        ("battle-truth", "tickInterval") => number(10, 300, 10),
        ("battle-truth", "maxUnits") => number(64, 1024, 64),
        ("postprocess", "intensity") => number(1, 10, 1),
        ("postprocess", "thresholdTenths") => number(1, 20, 1),
        ("unity-log", "level") => matches!(value.as_str(), Some("error" | "warning" | "info")),
        ("enemy-hp", "fontSize") => number(12, 28, 2),
        ("enemy-hp" | "friend-login-time", "scanIntervalMs") => number(500, 10000, 500),
        ("friend-login-time", "showSeconds") => value.is_boolean(),
        ("friend-login-time", "dateFormat") => {
            matches!(value.as_str(), Some("yyyy-MM-dd" | "MM-dd"))
        }
        ("ui", "refreshIntervalMs") => number(100, 1000, 50),
        ("ui", "scalePercent") => number(80, 140, 10),
        ("ui", "opacityPercent") => number(20, 100, 5),
        ("ui", "logLimit") => number(20, 200, 20),
        ("ui", "openHome") => value.is_boolean(),
        _ => false,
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
        let mut store = Self {
            path,
            data: defaults(),
            error: None,
        };
        match std::fs::read_to_string(&store.path) {
            Ok(text) => match serde_json::from_str::<Value>(&text)
                .context("配置不是有效 JSON")
                .and_then(merge)
            {
                Ok(data) => store.data = data,
                Err(e) => {
                    store.error = Some(format!("配置读取失败，使用默认值（原文件保留）：{e:#}"))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => store.error = Some(format!("配置读取失败：{e}")),
        }
        store
    }
    fn commit(&mut self, candidate: Value) -> Result<Value> {
        atomic_write(&self.path, &serde_json::to_vec_pretty(&candidate)?)?;
        self.data = candidate;
        self.error = None;
        Ok(self.data.clone())
    }
    fn set(&mut self, id: &str, key: &str, value: Value) -> Result<Value> {
        let value = if id == "hotkeys" {
            super::hotkeys::normalize(key, &value)?
        } else {
            value
        };
        if !valid(id, key, &value) {
            bail!("无效配置：{id}.{key}");
        }
        let mut candidate = self.data.clone();
        section(&mut candidate, id).context("未知插件")?[key] = value;
        super::hotkeys::validate(&candidate["hotkeys"])?;
        self.commit(candidate)
    }
    fn reset(&mut self, id: &str) -> Result<Value> {
        let mut candidate = self.data.clone();
        *section(&mut candidate, id).context("未知插件")? =
            section(&mut defaults(), id).context("未知插件")?.clone();
        if id == "battle" {
            for child in [
                "enemy-hp",
                "battle-tools",
                "enemy-inspector",
                "battle-truth",
                "battle-training",
                "battle-rng",
                "battle-camera",
            ] {
                *section(&mut candidate, child).unwrap() =
                    section(&mut defaults(), child).unwrap().clone();
            }
        }
        self.commit(candidate)
    }
}
fn merge(input: Value) -> Result<Value> {
    if input["version"] != 1 {
        bail!("不支持的配置版本");
    }
    let mut out = defaults();
    // Fold the old registrations into one plugin. Explicit new settings win.
    for (legacy, enabled_key, keys) in [
        ("battle-copilot", "copilotEnabled", &["maaIntervalMs", "maaWaitTimeoutSeconds", "maaAutoSquad", "maaSquadIndex", "maaRunCount"][..]),
        ("recruit-helper", "recruitOverlay", &["fontSize", "maxRows", "showCandidates"][..]),
    ] {
        let Some(old) = input["plugins"][legacy].as_object() else {
            continue;
        };
        if let Some(enabled) = old.get("enabled").and_then(Value::as_bool) {
            let globally_disabled = legacy == "battle-copilot"
                && input["plugins"]["battle"]["enabled"] == false;
            out["plugins"]["maa"][enabled_key] = (!globally_disabled && enabled).into();
        }
        for &key in keys {
            if let Some(value) = old.get(key).filter(|value| valid("maa", key, value)) {
                out["plugins"]["maa"][key] = value.clone();
            }
        }
    }
    for id in [
        "local-service",
        "stronghold-helper",
        "unity-log",
        "enemy-hp",
        "friend-login-time",
        "frame-rate",
        "battle",
        "battle-tools",
        "enemy-inspector",
        "battle-truth",
        "battle-training",
        "battle-rng",
        "maa",
        "battle-camera",
        "postprocess",
        "network-monitor",
        "ui",
        "hotkeys",
    ] {
        let source = if id == "ui" || id == "hotkeys" {
            &input[id]
        } else {
            &input["plugins"][id]
        };
        if source.is_null() {
            continue;
        }
        for (key, value) in source.as_object().context("配置分组必须是对象")? {
            if !valid(id, key, value) {
                bail!("无效配置：{id}.{key}");
            }
            section(&mut out, id).unwrap()[key] = if id == "hotkeys" {
                super::hotkeys::normalize(key, value)?
            } else {
                value.clone()
            };
        }
    }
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
