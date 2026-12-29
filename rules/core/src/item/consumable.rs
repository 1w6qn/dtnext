use std::collections::BTreeMap;

use crate::ext::{ext_read, ext_set_i64};
use crate::prelude::*;
use super::Resource;

pub const LOCATIONS: [&[&str]; 2] = [&["consumable"], &["reslock", "consumable"]];
const CURSOR: &[&str] = &["consumable", "instanceCursor"];

// ItemUtil.ConsumableInfo.IsValid 将 ts 视为首个不可使用的时间点。
pub fn active(ts: i64, now: i64) -> bool {
    ts < 0 || ts > now
}

fn instance_id(key: &str) -> Option<i32> {
    // 客户端实例号是 int，空键对应未指定实例的 0。
    if key.is_empty() {
        return Some(0);
    }
    key.parse().ok().filter(|&id| id >= 0)
}

struct Instance {
    key: String,
    ts: i64,
    count: i32,
}

fn instances(state: &mut PlayerState, item: &str) -> RuleResult<BTreeMap<i32, Instance>> {
    let mut result = BTreeMap::new();
    let Some(table) = state.object_row(&["consumable", item]) else { return Ok(result) };
    RuleError::internal_if(!table.is_object(), "消耗品实例表无效")?;
    for (key, row) in table.entries() {
        let id = instance_id(key).or_internal("消耗品实例编号无效")?;
        let ts = row.get_i64("ts").or_internal("消耗品实例缺少有效期")?;
        let count = row.get_i64("count")
            .and_then(|n| i32::try_from(n).ok())
            .filter(|&n| n >= 0)
            .or_internal("消耗品实例数量缺失、无效或溢出")?;
        let previous = result.insert(id, Instance { key: key.to_owned(), ts, count });
        RuleError::internal_if(previous.is_some(), "消耗品实例编号重复")?;
    }
    Ok(result)
}

fn next_instance_id(state: &mut PlayerState) -> RuleResult<i32> {
    let mut maximum = ext_read::<i32>(state, CURSOR)?.unwrap_or_default();
    RuleError::internal_if(maximum < 0, "消耗品实例游标无效")?;
    for path in LOCATIONS {
        let Some(items) = state.object_row(path) else { continue };
        RuleError::internal_if(!items.is_object(), "消耗品库存无效")?;
        for (_, instances) in items.entries() {
            RuleError::internal_if(!instances.is_object(), "消耗品实例表无效")?;
            for (key, _) in instances.entries() {
                maximum = maximum.max(instance_id(key).or_internal("消耗品实例编号无效")?);
            }
        }
    }
    maximum.checked_add(1).or_internal("消耗品实例编号已用尽")
}

#[track_caller]
pub fn grant(
    state: &mut PlayerState,
    item: &str,
    kind: &str,
    amount: i64,
    expiry: i64,
) -> RuleResult {
    let count = i32::try_from(amount).ok().filter(|&n| n > 0).or_internal("消耗品奖励数量无效")?;
    let saved = instances(state, item)?;
    if let Some(entry) = saved.values().find(|entry| entry.ts == expiry) {
        let next = entry.count.checked_add(count).or_internal("消耗品实例数量溢出")?;
        state.set_i64(&["consumable", item, &entry.key, "count"], i64::from(next))?;
    } else {
        let id = next_instance_id(state)?;
        state.try_update(|next| -> RuleResult {
            next.set_value(&["consumable", item, &id.to_string()], json!({ "ts": expiry, "count": count }))?;
            ext_set_i64(next, CURSOR, i64::from(id))?;
            Ok(())
        })?;
    }
    state.record_grant(item, kind, amount);
    Ok(())
}

pub struct Payment {
    item: String,
    debits: Vec<(String, i64)>,
}

impl Payment {
    pub fn apply(self, state: &mut PlayerState) -> RuleResult {
        state.try_update(|next| {
            for (key, count) in self.debits {
                Resource::Consumable(&self.item, &key).debit(next, None, &self.item, count)?;
            }
            Ok(())
        })
    }
}

fn plan(item: &str, mut remaining: i64, entries: impl IntoIterator<Item = Instance>) -> Option<Payment> {
    let mut debits = Vec::new();
    for entry in entries {
        let take = remaining.min(i64::from(entry.count));
        if take > 0 {
            debits.push((entry.key, take));
            remaining -= take;
        }
        if remaining == 0 {
            break;
        }
    }
    (remaining == 0).then(|| Payment { item: item.to_owned(), debits })
}

pub fn payment(
    state: &mut PlayerState,
    now: i64,
    item: &str,
    selected: Option<i64>,
    amount: i64,
) -> RuleResult<Option<Payment>> {
    let mut rows: Vec<_> = instances(state, item)?.into_iter()
        .filter(|(id, row)| active(row.ts, now) && selected.is_none_or(|want| want == i64::from(*id)))
        .collect();
    // 负时间戳表示永久有效，优先扣除最早到期的实例。
    rows.sort_unstable_by_key(|(id, row)| (row.ts < 0, row.ts.max(0), *id));
    Ok(plan(item, amount, rows.into_iter().map(|(_, row)| row)))
}

pub fn selected_payment(
    state: &mut PlayerState,
    now: i64,
    item: &str,
    instance: Option<&str>,
    amount: i64,
) -> RuleResult<Option<Payment>> {
    let Some(id) = instance_id(instance.unwrap_or_default()) else { return Ok(None) };
    payment(state, now, item, Some(i64::from(id)), amount)
}

pub fn permanent_count(state: &mut PlayerState, item: &str) -> RuleResult<i64> {
    Ok(instances(state, item)?.values()
        .filter(|row| row.ts < 0)
        .map(|row| i64::from(row.count))
        .sum())
}

pub fn debit_permanent(state: &mut PlayerState, item: &str, amount: i64) -> RuleResult {
    let permanent = instances(state, item)?.into_values().filter(|row| row.ts < 0);
    plan(item, amount, permanent).or_bad_request("永久消耗品数量不足")?.apply(state)
}
