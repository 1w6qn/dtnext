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
    ignore_legacy_key: bool,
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
        // 无期限的历史空键不参与发放或占号，保留原资产；商店支付仍严格核验实例。
        if ignore_legacy_key && key.is_empty() {
            continue;
        }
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

fn shop_instance_values(
    state: &mut PlayerState,
    item: &str,
    key: &str,
) -> Result<(i64, i64), RuleError> {
    let count = state
        .get_i64(&["consumable", item, key, "count"])
        .filter(|count| (0..=i64::from(i32::MAX)).contains(count))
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
    instance_ids(state, item, GrantSource::Shop, false)?
        .into_iter()
        .map(|(id, key)| {
            let (count, ts) = shop_instance_values(state, item, &key)?;
            Ok(Instance { id, key, count, ts })
        })
        .collect()
}

fn grant_ids(
    state: &mut PlayerState,
    item: &str,
    source: GrantSource,
) -> Result<BTreeMap<i32, String>, RuleError> {
    let ids = instance_ids(state, item, source, true)?;
    if source == GrantSource::Shop {
        for key in ids.values() {
            shop_instance_values(state, item, key)?;
        }
    }
    Ok(ids)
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
        if let Some((&id, _)) = grant_ids(state, other, source)?.last_key_value() {
            maximum = maximum.max(id);
        }
    }
    maximum.checked_add(1)
        .ok_or_else(|| RuleError::internal("Consumable Int32 instance IDs exhausted"))
}

/// Migrate only actual empty instance keys from the old generic reward path.
/// Keep the whole row (including any expiry), never rebuild or back up the save.
pub fn repair_legacy_empty_instances(
    state: &mut PlayerState,
    is_verified_permanent: impl Fn(&str) -> bool,
) -> Result<usize, RuleError> {
    let mut legacy: Vec<_> = state.object_keys(&["consumable"]).unwrap_or_default()
        .into_iter().filter(|id| state.contains(&["consumable", id, ""])).collect();
    if legacy.is_empty() {
        return Ok(0);
    }
    legacy.sort_unstable();
    let mut next = state.fork();
    let source = GrantSource::General;
    for item in &legacy {
        let mut row = next.get(&["consumable", item, ""])
            .and_then(|row| row.as_object().cloned())
            .ok_or_else(|| RuleError::internal("Invalid legacy consumable instance"))?;
        if !row.get("count").and_then(serde_json::Value::as_i64)
            .is_some_and(|count| (0..=i64::from(i32::MAX)).contains(&count))
        {
            return Err(RuleError::internal("Invalid legacy consumable count"));
        }
        if !row.get("ts").is_some_and(serde_json::Value::is_i64) {
            if row.contains_key("ts") {
                return Err(RuleError::internal("Invalid legacy consumable expiry"));
            }
            if row.len() != 1 || !is_verified_permanent(item) {
                return Err(RuleError::internal(format!(
                    "No verified lifetime for legacy consumable {item}"
                )));
            }
            row.insert("ts".into(), json!(-1));
        }
        let ids = grant_ids(&mut next, item, source)?;
        let maximum = ids.last_key_value().map_or(0, |(&id, _)| id).max(0);
        let id = next_instance_id(&mut next, item, source, maximum)?;
        next.set_value(&["consumable", item, &id.to_string()], serde_json::Value::Object(row))?;
        next.remove_value(&["consumable", item, ""])?;
        crate::ext::ext_set_i64(&mut next, source.cursor(), i64::from(id))?;
    }
    *state = next;
    Ok(legacy.len())
}

/// Sum only permanent instances, including pre-migration state. Used by
/// routes whose native request identifies the item, not an instance.
pub fn permanent_count(state: &mut PlayerState, item: &str) -> i64 {
    permanent_instances(state, item).into_iter().map(|(_, count)| count)
        .fold(0, i64::saturating_add)
}

fn permanent_instances(state: &mut PlayerState, item: &str) -> Vec<(String, i64)> {
    let mut instances = state.object_keys(&["consumable", item]).unwrap_or_default();
    instances.sort_unstable_by_key(|key| key.parse::<i32>().unwrap_or(0));
    instances.into_iter().filter_map(|key| {
        if !key.is_empty() && key.parse::<i32>().is_err() {
            return None;
        }
        let expiry = state.get_i64(&["consumable", item, &key, "ts"]).unwrap_or(-1);
        let count = state.get_i64(&["consumable", item, &key, "count"]).unwrap_or(0);
        (expiry <= 0 && count > 0).then_some((key, count))
    }).collect()
}

pub fn debit_permanent(state: &mut PlayerState, item: &str, amount: i64) -> Result<(), RuleError> {
    let mut remaining = amount;
    let mut next = state.fork();
    for (key, count) in permanent_instances(&mut next, item) {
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
    let ids = grant_ids(state, item, source)?;
    if let Some(key) = ids
        .values()
        .find(|key| state.get_i64(&["consumable", item, key, "ts"]) == Some(expiry))
    {
        let path = ["consumable", item, key, "count"];
        let count = state.get_i64(&path);
        let count = match source {
            GrantSource::LimitedGacha => Some(count.unwrap_or(0)),
            _ => count,
        };
        let next = count
            .and_then(|count| i32::try_from(count).ok())
            .filter(|count| *count >= 0)
            .and_then(|count| count.checked_add(amount))
            .ok_or_else(|| RuleError::internal("消耗品实例数量缺失、无效或溢出"))?;
        state.set_i64(&path, i64::from(next))?;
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
        assert_eq!(repair_legacy_empty_instances(&mut state, |id| id == "itempack_mod_6").unwrap(), 0);
    }

    #[test]
    fn legacy_repair_keeps_inventory_and_is_idempotent() {
        let original = br#"{"consumable":{
            "itempack_mod_6":{"":{"count":2},"9":{"ts":42,"count":1}},
            "ticket":{"":{"ts":76,"count":3}}
        }}"#;
        let mut state = PlayerState::from_save_json(original).unwrap();
        assert_eq!(repair_legacy_empty_instances(&mut state, |id| id == "itempack_mod_6").unwrap(), 2);
        assert_eq!(state.get(&["consumable","itempack_mod_6","10"]), Some(json!({"count":2,"ts":-1})));
        assert_eq!(state.get(&["consumable","ticket","11"]), Some(json!({"count":3,"ts":76})));
        assert_eq!(state.get(&["consumable","itempack_mod_6","9"]), Some(json!({"count":1,"ts":42})));
        assert!(!state.contains(&["consumable","itempack_mod_6",""]));
        let bytes = state.storage_bytes();
        assert_eq!(repair_legacy_empty_instances(&mut state, |id| id == "itempack_mod_6").unwrap(), 0);
        assert_eq!(state.storage_bytes(), bytes);
        assert_eq!(permanent_count(&mut state, "itempack_mod_6"), 2);
        assert!(debit_permanent(&mut state, "itempack_mod_6", 3).is_err());
        assert_eq!(state.storage_bytes(), bytes);
        debit_permanent(&mut state, "itempack_mod_6", 2).unwrap();
        assert_eq!(state.get_i64(&["consumable","itempack_mod_6","9","count"]), Some(1));
    }

    #[test]
    fn failed_migration_does_not_partially_rename_earlier_items() {
        let mut state = PlayerState::from_save_json(br#"{"consumable":{
            "a":{"":{"count":2}},
            "z":{"":{"count":"bad"}}
        }}"#).unwrap();
        let bytes = state.storage_bytes();
        assert!(repair_legacy_empty_instances(&mut state, |id| id == "a").is_err());
        assert_eq!(state.storage_bytes(), bytes);
    }
}
