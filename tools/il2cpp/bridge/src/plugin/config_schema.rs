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
            Rule::Choice { values, .. } => json!({"type":"enum","default":default,"values":values}),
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
        &[b!("enabled", false), i!("port", 8443, 1024, 65535, 1), b!("historyResources", false)],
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
            i!("fontSize", 16, 12, 28, 2),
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
            choices!("position", "right-top", "right-top", "left-top", "right-middle", "left-middle"),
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
            choices!("position", "left-below", "left-below", "right-below", "left", "right"),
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
            b!("captureBodies", false),
            b!("fullHttpBodies", false),
            Field { key: "exportDir", rule: Rule::Text { max_bytes: 4096 } },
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
