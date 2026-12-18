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
}

impl GrantSource {
    const ALL: [Self; 6] = [
        Self::Activity,
        Self::Crisis,
        Self::Mission,
        Self::Medal,
        Self::Shop,
        Self::LimitedGacha,
    ];

    fn cursor(self) -> &'static [&'static str] {
        match self {
            Self::Activity => &["consumable", "instanceCursor"],
            Self::Crisis => &["crisisV2", "consumableCursorV2"],
            Self::Mission => &["mission", "consumableCursorV2"],
            Self::Medal => &["medal", "consumableCursorV2"],
            Self::Shop => &["shop", "consumableCursorV1"],
            Self::LimitedGacha => &["gacha", "consumableCursorV3"],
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

    let mut maximum = ids.last_key_value().map_or(0, |(&id, _)| id).max(0);
    // 到期实例可以已经删除；各来源持久化的游标仍保留其已分配的编号。
    for origin in GrantSource::ALL {
        if let Some(value) = crate::ext::ext_get(state, origin.cursor()) {
            let cursor = value
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|id| *id >= 0)
                .ok_or_else(|| RuleError::internal("消耗品实例游标无效"))?;
            maximum = maximum.max(cursor);
        }
    }
    let other_items = match state.object_keys(&["consumable"]) {
        Some(items) => items,
        None if !state.contains(&["consumable"]) => Vec::new(),
        None => return Err(RuleError::internal("消耗品分区无效")),
    };
    for other in other_items.iter().filter(|other| other.as_str() != item) {
        if let Some((&id, _)) = grant_ids(state, other, source)?.last_key_value() {
            maximum = maximum.max(id);
        }
    }
    let id = maximum
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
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
