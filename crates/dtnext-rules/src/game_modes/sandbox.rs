use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

pub(super) const PARTITION: &str = "sandboxPerm";

pub(super) fn opens_new_topics(package: &Package) -> bool {
    dtnext_rules_core::gamedata::feature_flag(package, "IsSandboxPermFuncEnabled") != Some(false)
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
