// 取出时不再校验 CanReslock，以便资格调整后仍可取回历史物品。

use dtnext_rules_core::prelude::*;

pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
const CLASSIFY_TYPE_ENUM: &str = dtnext_data::enums::ITEM_CLASSIFY_TYPE;
const MAX_COUNT: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReslockKind {
    LockInventory,
    UnlockInventory,
    LockConsumable,
    UnlockConsumable,
}

impl ReslockKind {
    pub fn wire(self) -> &'static str {
        match self {
            Self::LockInventory => "lockInventory",
            Self::UnlockInventory => "unlockInventory",
            Self::LockConsumable => "lockConsumable",
            Self::UnlockConsumable => "unlockConsumable",
        }
    }

    fn depositing(self) -> bool {
        matches!(self, Self::LockInventory | Self::LockConsumable)
    }

    fn consumable(self) -> bool {
        matches!(self, Self::LockConsumable | Self::UnlockConsumable)
    }

    fn check_item(self, package: Option<&Package>, item_id: &str) -> RuleResult {
        let package = package.or_internal(if self.depositing() {
            "内容包未加载，无法校验保险库资格"
        } else {
            "内容包未加载，无法校验保险库物品分类"
        })?;
        let record = package.item(item_id)
            .ok_or_else(|| RuleError::bad_request(format!("物品不存在：{item_id}")))?;
        if self.depositing() && record.bool("CanReslock") != Some(true) {
            return Err(RuleError::bad_request(format!("该物品不可存入保险库：{item_id}")));
        }
        let class = record.enum_name("ClassifyType", CLASSIFY_TYPE_ENUM)
            .ok_or_else(|| RuleError::internal(format!("物品分类缺失：{item_id}")))?;
        let valid = if self.consumable() {
            class == "CONSUME"
        } else {
            matches!(class, "NORMAL" | "MATERIAL" | "MEMENTO")
        };
        if !valid {
            return Err(RuleError::bad_request(format!("保险库物品分类与操作不符：{item_id}")));
        }
        Ok(())
    }
}

fn validate_count(count: i64) -> RuleResult {
    RuleError::reject_if(!(1..=MAX_COUNT).contains(&count), "数量必须为正 int32")?;
    Ok(())
}

fn parse_inst(inst_id: &str) -> RuleResult<&str> {
    let valid = inst_id
        .parse::<i32>()
        .ok()
        .filter(|&v| v > 0)
        .filter(|v| v.to_string() == inst_id);
    valid.map(|_| inst_id).ok_or_else(|| {
        RuleError::bad_request(format!("消耗品实例 id 必须为规范正 int32：{inst_id}"))
    })
}

fn check_object(state: &mut PlayerState, path: &[&str]) -> RuleResult {
    if state.contains(path) && state.object_len(path).is_none() {
        return Err(RuleError::internal(format!("保险库相关存档结构损坏：{}", path.join("."))));
    }
    Ok(())
}

fn check_vault(state: &mut PlayerState) -> RuleResult {
    check_object(state, &["reslock"])?;
    for bucket in ["inventory", "consumable"] {
        if state.object_row(&["reslock", bucket]).is_some_and(|row| !row.is_object()) {
            return Err(RuleError::internal(format!("保险库存档结构损坏：reslock.{bucket}")));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Location {
    Bag,
    Vault,
}

#[derive(Default)]
struct Stock {
    count: i64,
    expiry: Option<i64>,
}

impl Location {
    fn read(self, state: &mut PlayerState, item: &str, instance: Option<&str>) -> RuleResult<Stock> {
        let bucket = if instance.is_some() { "consumable" } else { "inventory" };
        let bag = [bucket, item];
        let vault = ["reslock", bucket, item];
        let path: &[&str] = match self {
            Self::Bag => {
                check_object(state, &[bucket])?;
                &bag
            }
            Self::Vault => {
                check_vault(state)?;
                &vault
            }
        };
        let Some(entry) = state.object_row(path) else { return Ok(Stock::default()) };
        let Some(id) = instance else {
            let count = entry.as_i64().filter(|v| (0..=MAX_COUNT).contains(v))
                .ok_or_else(|| RuleError::internal(format!("保险库相关存档数量非法：{}", path.join("."))))?;
            return Ok(Stock { count, expiry: None });
        };
        if !entry.is_object() {
            return Err(RuleError::internal(format!("保险库相关存档结构损坏：{}", path.join("."))));
        }
        let Some(row) = entry.member(id) else { return Ok(Stock::default()) };
        let label = || format!("{}.{id}", path.join("."));
        if !row.is_object() {
            return Err(RuleError::internal(format!("保险库相关存档结构损坏：{}", label())));
        }
        let count = row.get_i64("count").filter(|v| (0..=MAX_COUNT).contains(v))
            .ok_or_else(|| RuleError::internal(format!("消耗品实例数量非法：{}", label())))?;
        let expiry = row.get_i64("ts")
            .ok_or_else(|| RuleError::internal(format!("消耗品实例有效期非法：{}", label())))?;
        Ok(Stock { count, expiry: Some(expiry) })
    }

    fn check_source(
        self, source: &Stock, item: &str, instance: Option<&str>, count: i64, now: i64,
    ) -> RuleResult {
        if let Some(id) = instance {
            let ts = source.expiry.ok_or_else(|| RuleError::bad_request(match self {
                Self::Bag => format!("消耗品实例不存在：{item}#{id}"),
                Self::Vault => format!("保险库内无该实例：{item}#{id}"),
            }))?;
            RuleError::reject_if(!dtnext_rules_core::item::consumable::active(ts, now), "消耗品实例已过期")?;
        }
        if source.count < count {
            let name = instance.map_or_else(|| item.to_owned(), |id| format!("{item}#{id}"));
            let available = source.count;
            return Err(RuleError::bad_request(match self {
                Self::Bag => format!("物品不足：{name} 持有 {available} < 需要 {count}"),
                Self::Vault => format!("保险库内物品不足：{name} 存有 {available} < 需要 {count}"),
            }));
        }
        Ok(())
    }
}

fn add_count(owned: i64, count: i64) -> RuleResult<i64> {
    owned.checked_add(count).filter(|v| *v <= MAX_COUNT).or_bad_request("保险库转移后数量超出 int32")
}

struct Transfer {
    bag: i64,
    vault: i64,
    expiry: Option<i64>,
}

impl Transfer {
    fn plan(
        state: &mut PlayerState, kind: ReslockKind, item: &str, instance: Option<&str>, count: i64, now: i64,
    ) -> RuleResult<Self> {
        let (from, to) = if kind.depositing() {
            (Location::Bag, Location::Vault)
        } else {
            (Location::Vault, Location::Bag)
        };
        let source = from.read(state, item, instance)?;
        from.check_source(&source, item, instance, count, now)?;
        let target = to.read(state, item, instance)?;
        RuleError::reject_if(
            target.expiry.is_some() && target.expiry != source.expiry,
            "消耗品实例有效期冲突",
        )?;
        let left = source.count - count;
        let added = add_count(target.count, count)?;
        let (bag, vault) = if kind.depositing() { (left, added) } else { (added, left) };
        Ok(Self { bag, vault, expiry: source.expiry })
    }

    fn apply(self, state: &mut PlayerState, item: &str, instance: Option<&str>) -> RuleResult {
        for bucket in ["inventory", "consumable"] {
            if !state.contains(&["reslock", bucket]) {
                state.set_value_with_delta_root(&["reslock"], &[bucket], json!({}))?;
            }
        }
        if let Some(id) = instance {
            let bag = ["consumable", item, id];
            let vault = ["reslock", "consumable", item, id];
            // 只补建缺席的一侧，已有实例的扩展字段和原始期限均保留。
            if state.contains(&bag) {
                state.set_value_with_delta_root(&bag, &["count"], json!(self.bag))?;
            } else {
                state.set_value(&bag, json!({"count": self.bag, "ts": self.expiry}))?;
            }
            if state.contains(&vault) {
                state.set_value_with_delta_root(&["reslock"], &["consumable", item, id, "count"], json!(self.vault))?;
            } else {
                state.set_value_with_delta_root(
                    &["reslock"], &vault[1..], json!({"count": self.vault, "ts": self.expiry}),
                )?;
            }
        } else {
            state.inventory_set(item, self.bag)?;
            state.set_value_with_delta_root(&["reslock"], &["inventory", item], json!(self.vault))?;
        }
        Ok(())
    }
}

pub fn apply_reslock(
    state: &mut PlayerState,
    package: Option<&Package>,
    kind: ReslockKind,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
    now: i64,
) -> RuleResult<i64> {
    validate_count(count)?;
    kind.check_item(package, item_id)?;
    let instance = kind.consumable().then(|| parse_inst(inst_id.unwrap_or_default())).transpose()?;
    state.try_update(|candidate| {
        let transfer = Transfer::plan(candidate, kind, item_id, instance, count, now)?;
        transfer.apply(candidate, item_id, instance)?;
        Ok(count)
    })
}
