use anyhow::{Context, Result};
use serde_json::{Value, json};

const GAME: &str = "请在游戏内插件面板调整。";
const CONNECTION: &str = "请在启动台选择服务器。";
type Options = &'static [(&'static str, &'static str)];

enum Access {
    Optional,
    Editable,
    ReadOnly(&'static str),
}

struct Plugin {
    id: &'static str,
    label: &'static str,
    access: Access,
    options: Options,
}

use Access::{Editable, Optional, ReadOnly};

// 离线编辑范围由桌面端决定，字段类型、默认值与取值范围来自当前桥工具。
const PLUGINS: &[Plugin] = &[
    Plugin {
        id: "friend-login-time",
        label: "好友登录时间",
        access: Optional,
        options: &[
            ("showSeconds", "显示秒数"),
            ("dateFormat", "日期格式"),
            ("scanIntervalMs", "扫描间隔（毫秒）"),
        ],
    },
    Plugin {
        id: "frame-rate",
        label: "帧率设置",
        access: Optional,
        options: &[("targetFps", "目标帧率"), ("disableVSync", "关闭垂直同步")],
    },
    Plugin {
        id: "postprocess",
        label: "泛光后处理",
        access: Optional,
        options: &[("intensity", "泛光强度"), ("thresholdTenths", "阈值 × 10")],
    },
    Plugin {
        id: "maa",
        label: "MAA 集成",
        access: Optional,
        options: &[
            ("copilotEnabled", "启用作业模块"),
            ("recruitOverlay", "显示公招建议"),
            ("fightTimes", "代理重复次数"),
            ("maaIntervalMs", "作业观察间隔（毫秒）"),
            ("maaWaitTimeoutSeconds", "单步等待上限（秒，0 为不限）"),
            ("maaAutoSquad", "自动开刷时按作业编队"),
            ("maaSquadIndex", "自动编队使用的队伍"),
            ("maaRunCount", "自动开刷次数"),
            ("fontSize", "公招字号"),
            ("maxRows", "公招推荐组数"),
            ("showCandidates", "显示候选干员"),
        ],
    },
    Plugin {
        id: "stronghold-helper",
        label: "卫戍协议辅助",
        access: Optional,
        options: &[
            ("autoRefresh", "看板自动刷新"),
            ("refreshMs", "刷新间隔（毫秒）"),
            ("horizonSeconds", "推演时间上限（秒）"),
        ],
    },
    Plugin {
        id: "battle",
        label: "战斗辅助",
        access: Optional,
        options: &[],
    },
    Plugin {
        id: "enemy-hp",
        label: "敌方血量",
        access: Editable,
        options: &[("fontSize", "字号"), ("scanIntervalMs", "扫描间隔（毫秒）")],
    },
    Plugin {
        id: "enemy-inspector",
        label: "敌方详情",
        access: Editable,
        options: &[
            ("showRoute", "显示路线"),
            ("highlight", "高亮敌人"),
            ("refreshMs", "刷新间隔（毫秒）"),
            ("position", "面板位置"),
        ],
    },
    Plugin {
        id: "battle-camera",
        label: "自由相机",
        access: Editable,
        options: &[("cameraSpeedPercent", "相机速度（%）")],
    },
    Plugin {
        id: "battle-stats",
        label: "战斗统计",
        access: Editable,
        options: &[],
    },
    Plugin {
        id: "battle-buffs",
        label: "入场增益",
        access: Editable,
        options: &[],
    },
    Plugin {
        id: "battle-timeline",
        label: "帧存档",
        access: Editable,
        options: &[],
    },
    Plugin {
        id: "battle-tools",
        label: "战斗快捷键",
        access: ReadOnly(GAME),
        options: &[],
    },
    Plugin {
        id: "battle-truth",
        label: "战斗记录",
        access: ReadOnly(GAME),
        options: &[],
    },
    Plugin {
        id: "battle-rng",
        label: "随机序列",
        access: ReadOnly(GAME),
        options: &[],
    },
    Plugin {
        id: "battle-training",
        label: "战斗训练",
        access: ReadOnly(GAME),
        options: &[],
    },
    Plugin {
        id: "local-service",
        label: "本地游戏服务",
        access: ReadOnly(CONNECTION),
        options: &[],
    },
    Plugin {
        id: "unity-log",
        label: "游戏日志",
        access: Editable,
        options: &[("level", "收集级别")],
    },
    Plugin {
        id: "network-monitor",
        label: "网络监控",
        access: ReadOnly(GAME),
        options: &[],
    },
];

struct Field {
    label: Option<&'static str>,
}

impl Plugin {
    fn field(&self, key: &str) -> Option<Field> {
        if key == "enabled" {
            return Some(Field { label: None });
        }
        let &(_, label) = self.options.iter().find(|(name, _)| *name == key)?;
        Some(Field { label: Some(label) })
    }

    fn section(&self, schema: &Value) -> &'static str {
        if self.id == "battle"
            || schema["battleChildren"]
                .as_array()
                .is_some_and(|children| children.iter().any(|child| child["id"] == self.id))
        {
            "battle"
        } else if matches!(self.id, "local-service" | "unity-log" | "network-monitor") {
            "diagnostics"
        } else {
            "general"
        }
    }

    fn fields<'a>(&self, schema: &'a Value) -> Option<&'a serde_json::Map<String, Value>> {
        let group = &schema["plugins"][self.id];
        if group["enabled"]["type"] == "bool" {
            group.as_object()
        } else {
            None
        }
    }
}

pub(super) fn label(id: &str) -> &str {
    PLUGINS.iter().find(|p| p.id == id).map_or(id, |p| p.label)
}

fn supported(rule: &Value) -> bool {
    matches!(rule["type"].as_str(), Some("bool" | "int" | "enum"))
}

pub(super) fn current<'a>(group: &'a Value, key: &str, rule: &'a Value) -> &'a Value {
    if group.is_boolean() && key == "enabled" {
        group
    } else {
        group.get(key).unwrap_or(&rule["default"])
    }
}

pub(super) fn edit_rule<'a>(schema: &'a Value, id: &str, key: &str) -> Result<&'a Value> {
    let plugin = PLUGINS
        .iter()
        .find(|p| p.id == id)
        .filter(|p| !matches!(p.access, ReadOnly(_)) && p.field(key).is_some())
        .context("只能修改本页列出的插件选项。")?;
    let rule = plugin
        .fields(schema)
        .and_then(|fields| fields.get(key))
        .filter(|rule| supported(rule))
        .context("当前客户端桥不支持此选项。")?;
    Ok(rule)
}

pub(super) fn rows(schema: &Value, doc: &Value) -> Vec<Value> {
    PLUGINS.iter().filter_map(|plugin| {
        let rules = plugin.fields(schema)?;
        let id = plugin.id;
        let fields: Vec<_> = rules.iter().filter_map(|(key, rule)| {
            if !supported(rule) {
                return None;
            }
            let Field { label } = plugin.field(key)?;
            let value = current(&doc["plugins"][id], key, rule);
            Some(json!({"key":key,"label":label,"value":value,"rule":rule}))
        }).collect();
        let explanation = match plugin.access {
            ReadOnly(hint) => hint,
            _ => "",
        };
        Some(json!({"id":id,"label":plugin.label,"section":plugin.section(schema),"fields":fields,"explanation":explanation}))
    }).collect()
}

pub(super) fn active_modules(schema: &Value, doc: &Value) -> Vec<&'static str> {
    PLUGINS
        .iter()
        .filter(|p| matches!(p.access, Optional))
        .filter_map(|p| {
            let rule = p.fields(schema)?.get("enabled")?;
            (current(&doc["plugins"][p.id], "enabled", rule) == true).then_some(p.id)
        })
        .collect()
}
