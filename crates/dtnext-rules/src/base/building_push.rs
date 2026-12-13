//! 基建内容解锁和奖池更新的通知观察点。只返回新变化，不持久化消息本身。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RuleError, WorkshopFormula, ext, formula_unlock};

const FORMULAS_SEEN: &[&str] = &["building", "pushWorkshopFormulas"];
const POOLS_SEEN: &[&str] = &["building", "pushRecyclePools"];

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    formulas: &HashMap<String, WorkshopFormula>,
) -> Result<Vec<Value>, RuleError> {
    let mut messages = Vec::new();
    refresh_music(state, package, now, &mut messages)?;
    refresh_formulas(state, package, formulas, &mut messages)?;
    crate::recycle::refresh_pool_ids(state, package, now)?;
    refresh_pools(state, &mut messages)?;
    Ok(messages)
}

fn refresh_music(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    messages: &mut Vec<Value>,
) -> Result<(), RuleError> {
    let Some(music) = package
        .root_record("building_data", "clz_Torappu_BuildingData")
        .and_then(|root| root.table("MusicData"))
    else {
        return Ok(());
    };
    let Some(rows) = music.list("MusicDatas") else {
        return Ok(());
    };
    let mut defaults = Vec::new();
    let mut backgrounds = Vec::new();
    let mut rows = (0..rows.len())
        .filter_map(|i| {
            let row = rows.table(i)?;
            Some((row.str("Key")?, row.table("Value")?))
        })
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|(id, row)| (row.i64("BgmSortId").unwrap_or(i64::MAX), *id));
    for (id, row) in rows {
        let path = ["building", "music", "state", id];
        if state.get(&path).and_then(|v| v["unlock"].as_bool()) == Some(true) {
            continue;
        }
        let Some(unlocked) = music_unlock_eligible(state, &row, now) else {
            continue;
        };
        let group = if row.str("UnlockType") == Some("Default") {
            &mut defaults
        } else {
            &mut backgrounds
        };
        state.set_value(
            &path,
            if unlocked {
                json!({"progress":null,"unlock":true})
            } else {
                json!({"progress":[0,1],"unlock":false})
            },
        )?;
        if unlocked {
            group.push(id);
        }
    }
    for ids in [defaults, backgrounds] {
        if !ids.is_empty() {
            messages.push(json!({"path":"buildingUnlockMusic", "payload":{"musicIdList":ids}}));
        }
    }
    Ok(())
}

/// Shared eligibility before the next normal sync updates the persisted music projection.
pub(crate) fn music_unlock_eligible(
    state: &mut PlayerState,
    row: &Record<'_>,
    now: i64,
) -> Option<bool> {
    match row.str("UnlockType")? {
        "Default" => Some(true),
        "MainBG" => {
            let params = row.list("UnlockParams")?;
            Some(
                !params.is_empty()
                    && (0..params.len()).all(|i| {
                        params.str(i).is_some_and(|bg| {
                            state
                                .get_i64(&["background", "bgs", bg, "unlock"])
                                .is_some_and(|ts| ts > 0 && ts <= now)
                        })
                    }),
            )
        }
        _ => None,
    }
}

fn refresh_formulas(
    state: &mut PlayerState,
    package: &Package,
    formulas: &HashMap<String, WorkshopFormula>,
    messages: &mut Vec<Value>,
) -> Result<(), RuleError> {
    if formulas.is_empty() {
        return Ok(());
    }
    let baseline = ext::ext_get(state, FORMULAS_SEEN);
    let mut seen: BTreeSet<String> = baseline
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut rooms = None;
    let mut rows = formulas
        .values()
        .filter(|f| !f.require_rooms.is_empty() || !f.require_stages.is_empty())
        .filter(|f| !seen.contains(&f.formula_id))
        .filter(|f| {
            let snapshot = rooms.get_or_insert_with(|| formula_unlock::room_unlock_snapshot(state));
            formula_unlock::requirements_satisfied_with(
                state,
                &f.require_rooms,
                &f.require_stages,
                snapshot,
            )
        })
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|f| &f.formula_id);
    let mut alerts = Vec::new();
    for f in rows {
        if seen.insert(f.formula_id.clone()) && baseline.is_some() {
            let name = package
                .record("item_table", "Items", &f.item_id)
                .and_then(|row| row.str("Name"))
                .unwrap_or(&f.item_id);
            alerts.push(json!({"text":format!("加工站解锁新配方：{name}"),"param":[]}));
        }
    }
    let next = json!(seen);
    if baseline.as_ref() != Some(&next) {
        ext::ext_set(state, FORMULAS_SEEN, next)?;
    }
    if !alerts.is_empty() {
        messages.push(json!({"path":"buildingUnlockWorkshopFormula","payload":{"alert":alerts}}));
    }
    Ok(())
}

fn refresh_pools(state: &mut PlayerState, messages: &mut Vec<Value>) -> Result<(), RuleError> {
    let baseline = ext::ext_get(state, POOLS_SEEN);
    let mut seen: BTreeMap<String, String> = baseline
        .as_ref()
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(slot, pool)| Some((slot.clone(), pool.as_str()?.to_owned())))
        .collect();
    let mut updates = BTreeSet::new();
    for slot in state
        .object_keys(&["building", "rooms", "RECYCLE"])
        .unwrap_or_default()
    {
        let Some(pool) = state
            .get_str(&["building", "rooms", "RECYCLE", &slot, "poolId"])
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if seen
            .insert(slot, pool.clone())
            .is_some_and(|old| old != pool)
        {
            updates.insert(pool);
        }
    }
    let next = json!(seen);
    if baseline.as_ref() != Some(&next) {
        ext::ext_set(state, POOLS_SEEN, next)?;
    }
    for pool in updates {
        messages.push(json!({"path":"buildingRecyclePoolUpdate","payload":{"newPoolId":pool}}));
    }
    Ok(())
}
