pub mod config {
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
}

mod config_schema {
    //! Canonical built-in plugin/UI config fields. Display labels live in the Lua form.
    use serde_json::{json, Value};

    pub(super) const FORMAT: u64 = 1;

    /// Battle lifecycle order and the settings keys exposed by the combined Lua plugin.
    pub(super) const BATTLE_CHILDREN: &[(&str, &str)] = &[
        ("enemy-hp", "hpEnabled"),
        ("battle-tools", "controlsEnabled"),
        ("enemy-inspector", "inspectorEnabled"),
        ("battle-truth", "recordingEnabled"),
        ("battle-training", "trainingEnabled"),
        ("battle-rng", "rngEnabled"),
        ("battle-camera", "cameraEnabled"),
        ("battle-stats", "statsEnabled"),
        ("battle-buffs", "buffsEnabled"),
        ("battle-timeline", "timelineEnabled"),
    ];

    enum Rule {
        Bool(bool),
        Text {
            max_bytes: usize,
        },
        Int {
            default: i64,
            min: i64,
            max: i64,
            step: i64,
        },
        Choice {
            default: &'static str,
            values: &'static [&'static str],
        },
    }

    pub(super) struct Field {
        pub key: &'static str,
        rule: Rule,
    }

    impl Field {
        pub fn default(&self) -> Value {
            match self.rule {
                Rule::Bool(value) => value.into(),
                Rule::Text { .. } => "".into(),
                Rule::Int { default, .. } => default.into(),
                Rule::Choice { default, .. } => default.into(),
            }
        }

        pub fn accepts(&self, value: &Value) -> bool {
            match self.rule {
                Rule::Bool(_) => value.is_boolean(),
                Rule::Text { max_bytes } => value.as_str().is_some_and(|s| {
                    s.len() <= max_bytes
                        && s.chars()
                            .all(|c| !c.is_control() || matches!(c, '\n' | '\r'))
                }),
                Rule::Int { min, max, step, .. } => value
                    .as_i64()
                    .is_some_and(|n| (min..=max).contains(&n) && (n - min) % step == 0),
                Rule::Choice { values, .. } => value.as_str().is_some_and(|s| values.contains(&s)),
            }
        }

        pub fn describe(&self) -> Value {
            let default = self.default();
            match self.rule {
                Rule::Bool(_) => json!({"type":"bool","default":default}),
                Rule::Text { max_bytes } => {
                    json!({"type":"text","default":default,"maxBytes":max_bytes})
                }
                Rule::Int { min, max, step, .. } => {
                    json!({"type":"int","default":default,"min":min,"max":max,"step":step})
                }
                Rule::Choice { values, .. } => {
                    json!({"type":"enum","default":default,"values":values})
                }
            }
        }
    }

    macro_rules! b {
        ($key:literal, $default:expr) => {
            Field {
                key: $key,
                rule: Rule::Bool($default),
            }
        };
    }
    macro_rules! i {
        ($key:literal, $default:expr, $min:expr, $max:expr, $step:expr) => {
            Field {
                key: $key,
                rule: Rule::Int {
                    default: $default,
                    min: $min,
                    max: $max,
                    step: $step,
                },
            }
        };
    }
    macro_rules! choices {
    ($key:literal, $default:literal, $($value:literal),+ $(,)?) => {
        Field { key:$key, rule:Rule::Choice { default:$default,values:&[$($value),+] } }
    };
}

    pub(super) const GROUPS: &[(&str, &[Field])] = &[
        (
            "unity-log",
            &[
                b!("enabled", true),
                choices!("level", "warning", "error", "warning", "info"),
            ],
        ),
        (
            "local-service",
            &[
                b!("enabled", false),
                i!("port", 8443, 1024, 65535, 1),
                b!("historyResources", false),
            ],
        ),
        (
            "stronghold-helper",
            &[
                b!("enabled", false),
                b!("autoRefresh", true),
                i!("refreshMs", 1000, 500, 5000, 500),
                i!("horizonSeconds", 120, 30, 300, 30),
                b!("trainingCapture", false),
            ],
        ),
        (
            "enemy-hp",
            &[
                b!("enabled", true),
                i!("fontSize", 10, 8, 16, 1),
                i!("scanIntervalMs", 2000, 500, 10000, 500),
            ],
        ),
        (
            "friend-login-time",
            &[
                b!("enabled", true),
                b!("showSeconds", true),
                choices!("dateFormat", "yyyy-MM-dd", "yyyy-MM-dd", "MM-dd"),
                i!("scanIntervalMs", 2000, 500, 10000, 500),
            ],
        ),
        (
            "frame-rate",
            &[
                b!("enabled", false),
                i!("targetFps", 120, 30, 360, 30),
                b!("disableVSync", false),
            ],
        ),
        ("battle", &[b!("enabled", true)]),
        (
            "battle-tools",
            &[
                b!("enabled", false),
                b!("showTime", true),
                b!("allow3x", false),
                b!("allow16x", false),
            ],
        ),
        (
            "enemy-inspector",
            &[
                b!("enabled", false),
                b!("showRoute", true),
                b!("highlight", true),
                i!("refreshMs", 100, 50, 500, 50),
                choices!(
                    "position",
                    "right-top",
                    "right-top",
                    "left-top",
                    "right-middle",
                    "left-middle"
                ),
            ],
        ),
        (
            "battle-camera",
            &[
                b!("enabled", false),
                i!("cameraSpeedPercent", 100, 25, 300, 25),
            ],
        ),
        (
            "battle-stats",
            &[
                b!("enabled", false),
                b!("headDps", true),
                i!("fontSize", 18, 14, 24, 2),
                choices!("density", "normal", "compact", "normal", "relaxed"),
                choices!("align", "left", "left", "center", "right"),
                choices!(
                    "position",
                    "left-below",
                    "left-below",
                    "right-below",
                    "left",
                    "right"
                ),
            ],
        ),
        ("battle-buffs", &[b!("enabled", false)]),
        ("battle-timeline", &[b!("enabled", false)]),
        (
            "battle-truth",
            &[
                b!("enabled", false),
                b!("snapshots", false),
                i!("tickInterval", 30, 10, 300, 10),
                i!("maxUnits", 256, 64, 1024, 64),
            ],
        ),
        (
            "battle-rng",
            &[
                b!("enabled", false),
                choices!("rngStream", "important", "important", "trivial"),
                choices!("rngMode", "double", "double", "value", "dice", "range"),
                i!("rngCount", 8, 1, 12, 1),
                i!("rngProbabilityPercent", 50, 0, 100, 1),
                i!("rngRangeMin", 0, i32::MIN as i64, i32::MAX as i64, 1),
                i!("rngRangeMax", 100, i32::MIN as i64, i32::MAX as i64, 1),
                i!("rngAdvanceCount", 1, 1, 10000, 1),
                b!("rngAllowEdit", false),
            ],
        ),
        (
            "maa",
            &[
                b!("enabled", true),
                b!("copilotEnabled", false),
                b!("recruitOverlay", true),
                i!("fightTimes", 1, 1, 99, 1),
                Field {
                    key: "themeCandidates",
                    rule: Rule::Text { max_bytes: 2048 },
                },
                i!("maaIntervalMs", 50, 25, 250, 25),
                i!("maaWaitTimeoutSeconds", 300, 0, 3600, 30),
                b!("maaAutoSquad", true),
                i!("maaSquadIndex", 4, 1, 4, 1),
                i!("maaRunCount", 1, 1, 999, 1),
                i!("fontSize", 18, 12, 22, 2),
                i!("maxRows", 3, 1, 4, 1),
                b!("showCandidates", true),
            ],
        ),
        (
            "battle-training",
            &[
                b!("enabled", false),
                b!("zeroCost", false),
                b!("zeroDeployCount", false),
                b!("deployAnywhere", false),
                b!("zeroCooldown", false),
                b!("infiniteCost", false),
                b!("noSp", false),
                b!("infiniteAmmo", false),
                b!("devourEnemies", false),
                b!("globalRange", false),
                b!("airTargeting", false),
                b!("trueAoe", false),
                b!("unlockCards", false),
                b!("cloneSupport", false),
                b!("allowDuplicates", false),
                i!("formationSourceSlot", 1, 1, 12, 1),
                b!("autoSkill", false),
                b!("godMode", false),
                i!("atkPercent", 100, 100, 1000, 50),
                i!("attackSpeedPercent", 100, 100, 1000, 50),
            ],
        ),
        (
            "postprocess",
            &[
                b!("enabled", false),
                i!("intensity", 5, 1, 10, 1),
                i!("thresholdTenths", 6, 1, 20, 1),
            ],
        ),
        (
            "network-monitor",
            &[
                b!("enabled", false),
                b!("safeObservation", true),
                b!("captureBodies", false),
                b!("fullHttpBodies", false),
                Field {
                    key: "exportDir",
                    rule: Rule::Text { max_bytes: 4096 },
                },
                b!("captureTcp", true),
                b!("captureHgsdk", true),
                b!("captureTcpPayloads", false),
                i!("capacity", 200, 20, 500, 20),
                i!("bodyLimitKb", 16, 1, 64, 1),
            ],
        ),
        (
            "ui",
            &[
                i!("refreshIntervalMs", 250, 100, 1000, 50),
                i!("scalePercent", 100, 80, 140, 10),
                i!("opacityPercent", 100, 20, 100, 5),
                i!("logLimit", 100, 20, 200, 20),
                b!("openHome", true),
            ],
        ),
    ];

    pub(super) fn field(id: &str, key: &str) -> Option<&'static Field> {
        GROUPS
            .iter()
            .find(|(group, _)| *group == id)?
            .1
            .iter()
            .find(|f| f.key == key)
    }
}
