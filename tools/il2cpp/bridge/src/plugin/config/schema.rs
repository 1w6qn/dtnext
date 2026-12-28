use crate::plugin::hotkeys;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

const FORMAT: u64 = 1;

// 顺序与战斗子模块生命周期一致。
const BATTLE_CHILDREN: &[(&str, &str)] = &[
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

struct Field {
    key: &'static str,
    rule: Rule,
}

impl Field {
    fn default(&self) -> Value {
        match self.rule {
            Rule::Bool(value) => value.into(),
            Rule::Text { .. } => "".into(),
            Rule::Int { default, .. } => default.into(),
            Rule::Choice { default, .. } => default.into(),
        }
    }

    fn accepts(&self, value: &Value) -> bool {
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

    fn describe(&self) -> Value {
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

macro_rules! boolean {
    ($key:literal, $default:expr) => {
        Field {
            key: $key,
            rule: Rule::Bool($default),
        }
    };
}
macro_rules! integer {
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
        Field {
            key: $key,
            rule: Rule::Choice { default: $default, values: &[$($value),+] },
        }
    };
}

const GROUPS: &[(&str, &[Field])] = &[
    (
        "unity-log",
        &[
            boolean!("enabled", true),
            choices!("level", "warning", "error", "warning", "info"),
        ],
    ),
    (
        "local-service",
        &[
            boolean!("enabled", false),
            integer!("port", 8443, 1024, 65535, 1),
            boolean!("historyResources", false),
        ],
    ),
    (
        "stronghold-helper",
        &[
            boolean!("enabled", false),
            boolean!("autoRefresh", true),
            integer!("refreshMs", 1000, 500, 5000, 500),
            integer!("horizonSeconds", 120, 30, 300, 30),
            boolean!("trainingCapture", false),
        ],
    ),
    (
        "enemy-hp",
        &[
            boolean!("enabled", true),
            integer!("fontSize", 10, 8, 16, 1),
            integer!("scanIntervalMs", 2000, 500, 10000, 500),
        ],
    ),
    (
        "friend-login-time",
        &[
            boolean!("enabled", true),
            boolean!("showSeconds", true),
            choices!("dateFormat", "yyyy-MM-dd", "yyyy-MM-dd", "MM-dd"),
            integer!("scanIntervalMs", 2000, 500, 10000, 500),
        ],
    ),
    (
        "frame-rate",
        &[
            boolean!("enabled", false),
            integer!("targetFps", 120, 30, 360, 30),
            boolean!("disableVSync", false),
        ],
    ),
    ("battle", &[boolean!("enabled", true)]),
    (
        "battle-tools",
        &[
            boolean!("enabled", false),
            boolean!("showTime", true),
            boolean!("allow3x", false),
            boolean!("allow16x", false),
        ],
    ),
    (
        "enemy-inspector",
        &[
            boolean!("enabled", false),
            boolean!("showRoute", true),
            boolean!("highlight", true),
            integer!("refreshMs", 100, 50, 500, 50),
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
            boolean!("enabled", false),
            integer!("cameraSpeedPercent", 100, 25, 300, 25),
        ],
    ),
    (
        "battle-stats",
        &[
            boolean!("enabled", false),
            boolean!("headDps", true),
            integer!("fontSize", 18, 14, 24, 2),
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
    ("battle-buffs", &[boolean!("enabled", false)]),
    ("battle-timeline", &[boolean!("enabled", false)]),
    (
        "battle-truth",
        &[
            boolean!("enabled", false),
            boolean!("snapshots", false),
            integer!("tickInterval", 30, 10, 300, 10),
            integer!("maxUnits", 256, 64, 1024, 64),
        ],
    ),
    (
        "battle-rng",
        &[
            boolean!("enabled", false),
            choices!("rngStream", "important", "important", "trivial"),
            choices!("rngMode", "double", "double", "value", "dice", "range"),
            integer!("rngCount", 8, 1, 12, 1),
            integer!("rngProbabilityPercent", 50, 0, 100, 1),
            integer!("rngRangeMin", 0, i32::MIN as i64, i32::MAX as i64, 1),
            integer!("rngRangeMax", 100, i32::MIN as i64, i32::MAX as i64, 1),
            integer!("rngAdvanceCount", 1, 1, 10000, 1),
            boolean!("rngAllowEdit", false),
        ],
    ),
    (
        "maa",
        &[
            boolean!("enabled", true),
            boolean!("copilotEnabled", false),
            boolean!("recruitOverlay", true),
            integer!("fightTimes", 1, 1, 99, 1),
            Field {
                key: "themeCandidates",
                rule: Rule::Text { max_bytes: 2048 },
            },
            integer!("maaIntervalMs", 50, 25, 250, 25),
            integer!("maaWaitTimeoutSeconds", 300, 0, 3600, 30),
            boolean!("maaAutoSquad", true),
            integer!("maaSquadIndex", 4, 1, 4, 1),
            integer!("maaRunCount", 1, 1, 999, 1),
            integer!("fontSize", 18, 12, 22, 2),
            integer!("maxRows", 3, 1, 4, 1),
            boolean!("showCandidates", true),
        ],
    ),
    (
        "battle-training",
        &[
            boolean!("enabled", false),
            boolean!("zeroCost", false),
            boolean!("zeroDeployCount", false),
            boolean!("deployAnywhere", false),
            boolean!("zeroCooldown", false),
            boolean!("infiniteCost", false),
            boolean!("noSp", false),
            boolean!("infiniteAmmo", false),
            boolean!("devourEnemies", false),
            boolean!("globalRange", false),
            boolean!("airTargeting", false),
            boolean!("trueAoe", false),
            boolean!("unlockCards", false),
            boolean!("cloneSupport", false),
            boolean!("allowDuplicates", false),
            integer!("formationSourceSlot", 1, 1, 12, 1),
            boolean!("autoSkill", false),
            boolean!("godMode", false),
            integer!("atkPercent", 100, 100, 1000, 50),
            integer!("attackSpeedPercent", 100, 100, 1000, 50),
        ],
    ),
    (
        "postprocess",
        &[
            boolean!("enabled", false),
            integer!("intensity", 5, 1, 10, 1),
            integer!("thresholdTenths", 6, 1, 20, 1),
        ],
    ),
    (
        "network-monitor",
        &[
            boolean!("enabled", false),
            boolean!("safeObservation", true),
            boolean!("captureBodies", false),
            boolean!("fullHttpBodies", false),
            Field {
                key: "exportDir",
                rule: Rule::Text { max_bytes: 4096 },
            },
            boolean!("captureTcp", true),
            boolean!("captureHgsdk", true),
            boolean!("captureTcpPayloads", false),
            integer!("capacity", 200, 20, 500, 20),
            integer!("bodyLimitKb", 16, 1, 64, 1),
        ],
    ),
    (
        "ui",
        &[
            integer!("refreshIntervalMs", 250, 100, 1000, 50),
            integer!("scalePercent", 100, 80, 140, 10),
            integer!("opacityPercent", 100, 20, 100, 5),
            integer!("logLimit", 100, 20, 200, 20),
            boolean!("openHome", true),
        ],
    ),
];

fn field(id: &str, key: &str) -> Option<&'static Field> {
    GROUPS
        .iter()
        .find(|(group, _)| *group == id)?
        .1
        .iter()
        .find(|f| f.key == key)
}

fn render_group(fields: &[Field], render: impl Fn(&Field) -> Value) -> Value {
    Value::Object(fields.iter().map(|f| (f.key.into(), render(f))).collect())
}

fn assemble(render: impl Fn(&Field) -> Value, hotkeys: Value) -> Value {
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
        return Some(hotkeys::defaults());
    }
    let (_, fields) = GROUPS.iter().find(|(group, _)| *group == id)?;
    Some(render_group(fields, Field::default))
}

pub fn defaults() -> Value {
    assemble(Field::default, hotkeys::defaults())
}

pub fn describe_schema() -> Value {
    let hotkeys = Value::Object(
        hotkeys::DEFINITIONS
            .iter()
            .map(|&(key, default, _)| {
                let rule =
                    json!({"type":"hotkey","default":default,"required":hotkeys::required(key)});
                (key.to_owned(), rule)
            })
            .collect(),
    );
    let mut rules = assemble(Field::describe, hotkeys);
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
        return hotkeys::normalize(key, value);
    }
    if field(id, key).is_some_and(|f| f.accepts(value)) {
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

pub(super) fn set(data: &mut Value, id: &str, key: &str, value: &Value) -> Result<()> {
    let value = normalize(id, key, value)?;
    section(data, id).context("未知插件")?[key] = value;
    hotkeys::validate(&data["hotkeys"])
}

pub(super) fn reset(data: &mut Value, id: &str) -> Result<()> {
    *section(data, id).context("未知插件")? = group_defaults(id).context("未知插件")?;
    if id == "battle" {
        for &(child, _) in BATTLE_CHILDREN {
            *section(data, child).context("未知战斗子模块")? =
                group_defaults(child).context("缺少战斗子模块默认配置")?;
        }
    }
    Ok(())
}

pub(super) fn merge(input: Value) -> Result<Value> {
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
        let target = section(&mut out, id).context("未知插件")?;
        for (key, value) in source.as_object().context("配置分组必须是对象")? {
            target[key] = normalize(id, key, value)?;
        }
    }
    hotkeys::preserve_existing(&mut out["hotkeys"], &input["hotkeys"]);
    hotkeys::validate(&out["hotkeys"])?;
    Ok(out)
}
