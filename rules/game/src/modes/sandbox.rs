mod push;
pub mod v2;
pub mod v3;

use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

pub(super) const PARTITION: &str = "sandboxPerm";

pub(super) fn opens_new_topics(package: &Package) -> bool {
    dtnext_rules_core::gamedata::feature_flag(package, "IsSandboxPermFuncEnabled") != Some(false)
}

pub(super) fn topic_started(basic: &Value, topic: &str, now: i64) -> Result<bool> {
    let row = basic.get(topic).with_context(|| format!("缺少生息演算主题配置 {topic}"))?;
    Ok(now >= row.config_positive("topicStartTime")?)
}

pub(super) fn require_entry(player: &mut PlayerState, basic: &Value, topic: &str, now: i64) -> Result<()> {
    anyhow::ensure!(topic_started(basic, topic, now)?, "生息演算主题尚未开放");
    anyhow::ensure!(
        dtnext_rules_core::activity::stage_3_8_cleared(player),
        "生息演算需要先通关主线 3-8"
    );
    Ok(())
}

pub(super) trait ConfigValue {
    fn config_i64(&self, key: &str) -> Result<i64>;
    fn config_count(&self, key: &str) -> Result<i64> {
        let value = self.config_i64(key)?;
        anyhow::ensure!(value >= 0, "生息演算配置 {key} 不能为负数");
        Ok(value)
    }
    fn config_positive(&self, key: &str) -> Result<i64> {
        let value = self.config_i64(key)?;
        anyhow::ensure!(value > 0, "生息演算配置 {key} 必须为正数");
        Ok(value)
    }
}

impl ConfigValue for Value {
    fn config_i64(&self, key: &str) -> Result<i64> {
        self.get(key)
            .and_then(Value::as_i64)
            .with_context(|| format!("生息演算配置 {key} 缺失或不是整数"))
    }
}

pub(super) struct Technology<'a> {
    pub cost: i64,
    pub base_level: i64,
    pub prerequisite: Option<&'a str>,
}

pub(super) struct Context<'a, Mode = ()> {
    pub player: &'a mut PlayerState,
    pub package: &'a Package,
    pub template_shop: Option<&'a crate::TemplateShopTables>,
    pub topic: &'a str,
    pub data: &'a Value,
    pub items: &'a Value,
    pub basic: &'a Value,
    pub save: Value,
    pub private: Value,
    pub uid: &'a str,
    pub now: i64,
    pub mode: Mode,
}

impl<Mode> Context<'_, Mode> {
    pub(super) fn technology(&self, id: &str) -> Result<Technology<'_>> {
        let row = self.data["developmentData"]
            .get(id)
            .filter(|row| row["techId"] == id)
            .with_context(|| format!("生息演算科技节点 {id} 缺失或索引不符"))?;
        let prerequisite = match &row["frontNodeId"] {
            Value::Null => None,
            Value::String(front) => (!front.is_empty()).then_some(front.as_str()),
            _ => anyhow::bail!("生息演算科技节点 {id} 的前置节点无效"),
        };
        Ok(Technology {
            cost: row.config_count("tokenCost")?,
            base_level: row.config_count("limitBaseLevel")?,
            prerequisite,
        })
    }

    pub(super) fn technology_cost<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Result<i64> {
        ids.map(|id| self.technology(id).map(|node| node.cost)).sum()
    }

    pub fn battle_id(&self, sequence: u64, stage_id: &str) -> String {
        let hi = crate::tower::tower_seed(self.uid, sequence, self.now, stage_id);
        let lo = crate::tower::tower_seed(self.uid, sequence, self.now, self.topic);
        format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            hi >> 32,
            (hi >> 16) & 0xffff,
            hi & 0xfff,
            ((lo >> 48) & 0x3fff) | 0x8000,
            lo & 0xffffffffffff,
        )
    }

    pub(super) fn credit_shop(&mut self, shop: &str, points: i64) -> Result<i64> {
        let room = self.template_shop
            .and_then(|tables| tables.sandbox_points_room(self.player, shop, self.now));
        let amount = points.max(0).min(room.unwrap_or(i64::MAX));
        if amount > 0 {
            let path = ["tshop", shop, "coin"];
            let balance = self.player.get_i64_or_zero(&path).max(0);
            self.player.set_i64(&path, balance.saturating_add(amount))?;
        }
        Ok(amount)
    }

    pub fn finish_private(self, extension: &str, previous: Value) -> Result<()> {
        if self.private != previous {
            self.player.set_value(&["dnExt", extension, self.topic], self.private)?;
        }
        Ok(())
    }
}

pub(super) fn root_defaults(player: &mut PlayerState) -> Result<()> {
    player.set_if_missing(&[PARTITION, "isClose"], || json!(false))
}

pub(super) fn number(value: &Value) -> i64 {
    value.i64_or_zero()
}

pub(super) fn flag(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| number(value) != 0)
}

pub(super) fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn required_text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value.field_str(key)
        .filter(|text| !text.is_empty())
        .with_context(|| format!("缺少 {key}"))
}

pub(super) fn items(package: &Package, items: Value) -> Result<Map<String, Value>> {
    use dtnext_rules_core::tables::SANDBOX_ITEM_TYPE;

    let Value::Object(mut items) = items else {
        anyhow::bail!("缺少生息演算道具表");
    };
    for (id, row) in &mut items {
        let kind = package.enum_text(SANDBOX_ITEM_TYPE, &row["itemType"])
            .with_context(|| format!("生息演算道具 {id} 的类型无效"))?;
        row["itemType"] = kind.into();
    }
    Ok(items)
}

// 同一份声明定义对外动作及执行入口。前置条件先于参数读取，保持错误返回顺序。
macro_rules! actions {
    (|$ctx:ident, $req:ident $(, $action:ident)?| $(
        $($variant:ident)|+ $(if $guard:path)? => $handler:expr,
    )+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Action { $($($variant,)+)+ }

        impl Action {
            fn execute(self, $ctx: &mut Context<'_>, $req: &Value) -> Result<Value> {
                $(let $action = self;)?
                match self {
                    $($(Self::$variant)|+ => {
                        $($guard($ctx)?;)?
                        $handler
                    },)+
                }
            }
        }
    };
}
pub(super) use actions;
