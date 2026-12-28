use std::collections::BTreeMap;
use crate::prelude::*;
use dtnext_state::ObjectRow;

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

struct SavedInstance<'a> {
    key: &'a str,
    row: ObjectRow<'a>,
}

impl SavedInstance<'_> {
    fn shop_values(&self) -> RuleResult<(i32, i64)> {
        let count = self.row.get_i64("count").and_then(instance_count)
            .or_bad_request("商店消耗品实例数量缺失或无效")?;
        let ts = self.row.get_i64("ts").or_bad_request("商店消耗品实例期限缺失或无效")?;
        Ok((count, ts))
    }
}

fn instances<'a>(
    state: &'a mut PlayerState,
    item: &str,
    source: GrantSource,
) -> RuleResult<BTreeMap<i32, SavedInstance<'a>>> {
    let mut ids = BTreeMap::new();
    let Some(table) = state.object_row(&["consumable", item]) else { return Ok(ids) };
    if !table.is_object() {
        return Err(source.invalid_record("消耗品实例表无效"));
    }
    let mut rows: Vec<_> = table.entries().collect();
    rows.sort_unstable_by_key(|&(key, _)| key);
    for (key, row) in rows {
        let id = match key.parse::<i32>() {
            Ok(id) if source != GrantSource::Shop || id > 0 => id,
            Err(_) if matches!(source, GrantSource::Activity | GrantSource::Crisis) => continue,
            _ => return Err(source.invalid_record("消耗品实例键不是有效 Int32")),
        };
        if ids.insert(id, SavedInstance { key, row }).is_some() {
            return Err(source.invalid_record("消耗品实例编号重复"));
        }
    }
    Ok(ids)
}

fn instance_count(count: i64) -> Option<i32> {
    i32::try_from(count).ok().filter(|count| *count >= 0)
}

pub fn shop_payment_instances(state: &mut PlayerState, item: &str) -> RuleResult<Vec<Instance>> {
    instances(state, item, GrantSource::Shop)?.into_iter().map(|(id, instance)| {
        let (count, ts) = instance.shop_values()?;
        Ok(Instance { id, key: instance.key.to_owned(), count: i64::from(count), ts })
    }).collect()
}

fn next_instance_id(
    state: &mut PlayerState,
    item: &str,
    source: GrantSource,
    mut maximum: i32,
) -> RuleResult<i32> {
    for origin in GrantSource::ALL {
        if let Some(value) = crate::ext::ext_get(state, origin.cursor()) {
            let cursor = value
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|id| *id >= 0).or_internal("Invalid consumable instance cursor")?;
            maximum = maximum.max(cursor);
        }
    }
    let items = match state.object_keys(&["consumable"]) {
        Some(items) => items,
        None if !state.contains(&["consumable"]) => Vec::new(),
        None => return Err(RuleError::internal("Invalid consumable inventory")),
    };
    for other in items.iter().filter(|other| other.as_str() != item) {
        let ids = instances(state, other, source)?;
        if source == GrantSource::Shop {
            for instance in ids.values() {
                instance.shop_values()?;
            }
        }
        if let Some((&id, _)) = ids.last_key_value() {
            maximum = maximum.max(id);
        }
    }
    maximum.checked_add(1).or_internal("Consumable Int32 instance IDs exhausted")
}

/// 只指定物品而未指定实例的请求只能消耗永久实例。
pub fn permanent_count(state: &mut PlayerState, item: &str) -> i64 {
    permanent_instances(state, item).map(|(_, _, count)| count)
        .fold(0, i64::saturating_add)
}

fn permanent_instances<'a>(
    state: &'a mut PlayerState,
    item: &str,
) -> impl Iterator<Item = (i32, &'a str, i64)> + 'a {
    state.object_rows(&["consumable", item]).into_iter().flatten()
        .filter_map(|(key, row)| {
            let id = if key.is_empty() { 0 } else { key.parse().ok()? };
            if row.get_i64_or_zero("ts") > 0 {
                return None;
            }
            let count = row.get_i64("count")?;
            (count > 0).then_some((id, key.as_ref(), count))
        })
}

pub fn debit_permanent(state: &mut PlayerState, item: &str, amount: i64) -> RuleResult {
    let mut remaining = amount;
    let mut next = state.fork();
    let mut instances: Vec<_> = permanent_instances(&mut next, item)
        .map(|(id, key, count)| (id, key.to_owned(), count)).collect();
    // 旧档允许空键或带前导零的编号，同一编号仍按键名顺序扣减。
    instances.sort_unstable();
    for (_, key, count) in instances {
        if remaining <= 0 {
            break;
        }
        let take = remaining.min(count);
        next.set_i64(&["consumable", item, &key, "count"], count - take)?;
        remaining -= take;
    }
    RuleError::reject_if(remaining != 0, "Insufficient permanent consumable quantity")?;
    *state = next;
    Ok(())
}

#[track_caller]
pub fn grant(
    state: &mut PlayerState,
    item: &str,
    kind: &str,
    amount: i64,
    expiry: i64,
    source: GrantSource,
) -> RuleResult {
    credit_instance(state, item, amount, expiry, source)?;
    state.record_grant(item, kind, amount);
    Ok(())
}

#[track_caller]
fn credit_instance(
    state: &mut PlayerState,
    item: &str,
    amount: i64,
    expiry: i64,
    source: GrantSource,
) -> RuleResult {
    let amount = i32::try_from(amount).ok().filter(|amount| *amount > 0).or_internal("消耗品奖励数量无效")?;
    let ids = instances(state, item, source)?;
    let mut matching = None;
    for instance in ids.values() {
        let count = if source == GrantSource::Shop {
            // 商店校验全部实例，合并时只使用同期限的最小编号。
            let (count, ts) = instance.shop_values()?;
            if matching.is_some() || ts != expiry { continue; }
            count
        } else {
            if instance.row.get_i64("ts") != Some(expiry) { continue; }
            instance.row.get_i64("count")
                .or_else(|| (source == GrantSource::LimitedGacha).then_some(0))
                .and_then(instance_count).or_internal("消耗品实例数量缺失、无效或溢出")?
        };
        matching = Some((instance.key.to_owned(), count));
        if source != GrantSource::Shop { break; }
    }
    if let Some((key, count)) = matching {
        let next = count.checked_add(amount).or_internal("消耗品实例数量缺失、无效或溢出")?;
        state.set_i64(&["consumable", item, &key, "count"], i64::from(next))?;
        return Ok(());
    }

    let maximum = ids.last_key_value().map_or(0, |(&id, _)| id).max(0);
    let id = next_instance_id(state, item, source, maximum)?;
    let key = id.to_string();
    state.try_update(|next| {
        next.set_value(
            &["consumable", item, &key],
            json!({ "ts": expiry, "count": amount }),
        )?;
        crate::ext::ext_set_i64(next, source.cursor(), i64::from(id))?;
        Ok(())
    })
}

/// 正的 ts 是消耗品实例的有效期；缺失/非正值保留永久条目语义，边界 ts==now 仍有效。
pub fn check_expiry(
    state: &mut PlayerState,
    item_id: &str,
    inst_id: Option<&str>,
    now: i64,
) -> RuleResult {
    let expiry = state.get_i64_or_zero(&["consumable", item_id, inst_id.unwrap_or(""), "ts"]);
    RuleError::reject_if(expiry > 0 && expiry < now, "物品已过期")?;
    Ok(())
}
