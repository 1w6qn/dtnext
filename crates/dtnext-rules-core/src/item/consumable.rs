use std::collections::BTreeMap;

use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GrantSource {
    Activity,
    Crisis,
    Mission,
    Medal,
    Shop,
    LimitedGacha,
    General,
}

impl GrantSource {
    const ALL: [Self; 7] = [
        Self::Activity,
        Self::Crisis,
        Self::Mission,
        Self::Medal,
        Self::Shop,
        Self::LimitedGacha,
        Self::General,
    ];

    fn cursor(self) -> &'static [&'static str] {
        match self {
            Self::Activity => &["consumable", "instanceCursor"],
            Self::Crisis => &["crisisV2", "consumableCursorV2"],
            Self::Mission => &["mission", "consumableCursorV2"],
            Self::Medal => &["medal", "consumableCursorV2"],
            Self::Shop => &["shop", "consumableCursorV1"],
            Self::LimitedGacha => &["gacha", "consumableCursorV3"],
            Self::General => &["consumable", "standardCursorV1"],
        }
    }

    fn invalid_record(self, message: &str) -> RuleError {
        if self == Self::Shop {
            RuleError::bad_request(message)
        } else {
            RuleError::internal(message)
        }
    }
}

pub struct Instance {
    pub id: i32,
    pub key: String,
    pub ts: i64,
    pub count: i64,
}

fn instance_ids(
    state: &mut PlayerState,
    item: &str,
    source: GrantSource,
) -> Result<BTreeMap<i32, String>, RuleError> {
    let path = ["consumable", item];
    let mut ids = BTreeMap::new();
    let Some(keys) = state.object_keys(&path) else {
        return if state.contains(&path) {
            Err(source.invalid_record("消耗品实例表无效"))
        } else {
            Ok(ids)
        };
    };
    for key in keys {
        let id = match key.parse::<i32>() {
            Ok(id) if source != GrantSource::Shop || id > 0 => id,
            Err(_) if matches!(source, GrantSource::Activity | GrantSource::Crisis) => continue,
            _ => return Err(source.invalid_record("消耗品实例键不是有效 Int32")),
        };
        if ids.insert(id, key).is_some() {
            return Err(source.invalid_record("消耗品实例编号重复"));
        }
    }
    Ok(ids)
}

fn instance_count(count: i64) -> Option<i32> {
    i32::try_from(count).ok().filter(|count| *count >= 0)
}

fn shop_instance_values(
    state: &mut PlayerState,
    item: &str,
    key: &str,
) -> Result<(i32, i64), RuleError> {
    let count = state
        .get_i64(&["consumable", item, key, "count"])
        .and_then(instance_count)
        .ok_or_else(|| RuleError::bad_request("商店消耗品实例数量缺失或无效"))?;
    let ts = state
        .get_i64(&["consumable", item, key, "ts"])
        .ok_or_else(|| RuleError::bad_request("商店消耗品实例期限缺失或无效"))?;
    Ok((count, ts))
}

pub fn shop_payment_instances(
    state: &mut PlayerState,
    item: &str,
) -> Result<Vec<Instance>, RuleError> {
    instance_ids(state, item, GrantSource::Shop)?
        .into_iter()
        .map(|(id, key)| {
            let (count, ts) = shop_instance_values(state, item, &key)?;
            Ok(Instance { id, key, count: i64::from(count), ts })
        })
        .collect()
}

fn next_instance_id(
    state: &mut PlayerState,
    item: &str,
    source: GrantSource,
    mut maximum: i32,
) -> Result<i32, RuleError> {
    for origin in GrantSource::ALL {
        if let Some(value) = crate::ext::ext_get(state, origin.cursor()) {
            let cursor = value
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|id| *id >= 0)
                .ok_or_else(|| RuleError::internal("Invalid consumable instance cursor"))?;
            maximum = maximum.max(cursor);
        }
    }
    let items = match state.object_keys(&["consumable"]) {
        Some(items) => items,
        None if !state.contains(&["consumable"]) => Vec::new(),
        None => return Err(RuleError::internal("Invalid consumable inventory")),
    };
    for other in items.iter().filter(|other| other.as_str() != item) {
        let ids = instance_ids(state, other, source)?;
        if source == GrantSource::Shop {
            for key in ids.values() {
                shop_instance_values(state, other, key)?;
            }
        }
        if let Some((&id, _)) = ids.last_key_value() {
            maximum = maximum.max(id);
        }
    }
    maximum.checked_add(1)
        .ok_or_else(|| RuleError::internal("Consumable Int32 instance IDs exhausted"))
}

/// 只指定物品而未指定实例的请求只能消耗永久实例。
pub fn permanent_count(state: &mut PlayerState, item: &str) -> i64 {
    permanent_instances(state, item).map(|(_, _, count)| count)
        .fold(0, i64::saturating_add)
}

fn permanent_instances<'a>(
    state: &'a mut PlayerState,
    item: &'a str,
) -> impl Iterator<Item = (i32, String, i64)> + 'a {
    state.object_keys(&["consumable", item]).into_iter().flatten()
        .filter_map(move |key| {
            let id = if key.is_empty() { 0 } else { key.parse().ok()? };
            if state.get_i64(&["consumable", item, &key, "ts"]).is_some_and(|ts| ts > 0) {
                return None;
            }
            let count = state.get_i64(&["consumable", item, &key, "count"])?;
            (count > 0).then_some((id, key, count))
        })
}

pub fn debit_permanent(state: &mut PlayerState, item: &str, amount: i64) -> Result<(), RuleError> {
    let mut remaining = amount;
    let mut next = state.fork();
    let mut instances: Vec<_> = permanent_instances(&mut next, item).collect();
    instances.sort_unstable_by_key(|(id, _, _)| *id);
    for (_, key, count) in instances {
        if remaining <= 0 {
            break;
        }
        let take = remaining.min(count);
        next.set_i64(&["consumable", item, &key, "count"], count - take)?;
        remaining -= take;
    }
    if remaining != 0 {
        return Err(RuleError::bad_request("Insufficient permanent consumable quantity"));
    }
    *state = next;
    Ok(())
}

pub fn grant(
    state: &mut PlayerState,
    item: &str,
    amount: i64,
    expiry: i64,
    source: GrantSource,
) -> Result<(), RuleError> {
    let amount = i32::try_from(amount)
        .ok()
        .filter(|amount| *amount > 0)
        .ok_or_else(|| RuleError::internal("消耗品奖励数量无效"))?;
    let ids = instance_ids(state, item, source)?;
    let matching = if source == GrantSource::Shop {
        // 商店须校验全部实例，但合并时只使用同期限的最小编号。
        let mut matching = None;
        for key in ids.values() {
            let (count, ts) = shop_instance_values(state, item, key)?;
            if ts == expiry && matching.is_none() {
                matching = Some((key, count));
            }
        }
        matching
    } else if let Some(key) = ids.values()
        .find(|key| state.get_i64(&["consumable", item, key, "ts"]) == Some(expiry))
    {
        let count = state.get_i64(&["consumable", item, key, "count"])
            .or_else(|| (source == GrantSource::LimitedGacha).then_some(0))
            .and_then(instance_count)
            .ok_or_else(|| RuleError::internal("消耗品实例数量缺失、无效或溢出"))?;
        Some((key, count))
    } else {
        None
    };
    if let Some((key, count)) = matching {
        let next = count.checked_add(amount)
            .ok_or_else(|| RuleError::internal("消耗品实例数量缺失、无效或溢出"))?;
        state.set_i64(&["consumable", item, key, "count"], i64::from(next))?;
        return Ok(());
    }

    let maximum = ids.last_key_value().map_or(0, |(&id, _)| id).max(0);
    let id = next_instance_id(state, item, source, maximum)?;
    let key = id.to_string();
    let mut next = state.fork();
    next.set_value(
        &["consumable", item, &key],
        json!({ "ts": expiry, "count": amount }),
    )?;
    crate::ext::ext_set_i64(&mut next, source.cursor(), i64::from(id))?;
    *state = next;
    Ok(())
}

/// 正的 ts 是消耗品实例的有效期；缺失/非正值保留永久条目语义，边界 ts==now 仍有效。
pub fn check_expiry(
    state: &mut PlayerState,
    item_id: &str,
    inst_id: Option<&str>,
    now: i64,
) -> Result<(), RuleError> {
    let expiry = state
        .get_i64(&["consumable", item_id, inst_id.unwrap_or(""), "ts"])
        .unwrap_or(0);
    if expiry > 0 && expiry < now {
        return Err(RuleError::bad_request("物品已过期"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_rewards_use_native_integer_instances() {
        let mut state = PlayerState::from_save_json(br#"{"consumable":{
            "unrelated":{"8":{"ts":19,"count":1}}
        }}"#).unwrap();
        super::super::grant(&mut state, None, 25, "itempack_mod_6", "ITEM_PACK", 2).unwrap();
        super::super::grant(&mut state, None, 25, "itempack_mod_6", "ITEM_PACK", 5).unwrap();
        assert_eq!(state.get(&["consumable", "itempack_mod_6", "9"]),
            Some(json!({"ts":-1,"count":7})));
        assert!(!state.contains(&["consumable", "itempack_mod_6", ""]));
    }
}
