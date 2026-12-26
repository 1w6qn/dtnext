use std::collections::{BTreeMap, BTreeSet, HashMap};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{BUILDING_TABLE, ITEMS_CONTAINER, ITEM_TABLE};
use crate::{WorkshopFormula, ext, formula_unlock};

const FORMULAS_SEEN: &[&str] = &["building", "pushWorkshopFormulas"];
const POOLS_SEEN: &[&str] = &["building", "pushRecyclePools"];

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    formulas: &HashMap<String, WorkshopFormula>,
) -> RuleResult<Vec<Value>> {
    let mut messages = Vec::new();
    refresh_music(state, package, now, &mut messages)?;
    refresh_formulas(state, package, formulas, &mut messages)?;
    let pools = crate::recycle::refresh_pool_ids(state, package, now)?;
    refresh_pools(state, pools, &mut messages)?;
    Ok(messages)
}

struct MusicOrder(Vec<usize>);

fn refresh_music(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    messages: &mut Vec<Value>,
) -> RuleResult {
    let Some(music) = package
        .root(BUILDING_TABLE)
        .and_then(|root| root.table("MusicData"))
    else {
        return Ok(());
    };
    let rows = some_or!(music.list("MusicDatas"), return Ok(()));
    let mut defaults = Vec::new();
    let mut backgrounds = Vec::new();
    let order = package.cached_projection(|| -> RuleResult<MusicOrder> {
        let mut entries = Vec::with_capacity(rows.len());
        for i in 0..rows.len() {
            let entry = rows.table(i).or_internal("基建音乐记录无效")?;
            let sort = entry.table("Value").or_internal("基建音乐缺少配置")?.require_i64("BgmSortId")?;
            entries.push((sort, entry.require_str("Key")?, i));
        }
        entries.sort_unstable_by_key(|&(sort, id, _)| (sort, id));
        Ok(MusicOrder(entries.into_iter().map(|(_, _, i)| i).collect()))
    });
    let order = order.as_ref().as_ref().map_err(Clone::clone)?;
    for &index in &order.0 {
        let Some(entry) = rows.table(index) else { continue };
        let (Some(id), Some(row)) = (entry.str("Key"), entry.table("Value")) else { continue };
        let path = ["building", "music", "state", id];
        let has_locked_defaults = if let Some(saved) = state.object_row(&path) {
            match saved.get_value("unlock") {
                Some(Value::Bool(true)) => continue,
                Some(Value::Bool(false)) => saved.has_ordered_fields(&["progress", "unlock"])
                    && saved.array_json("progress") == Some(b"[0,1]"),
                _ => false,
            }
        } else {
            false
        };
        let unlocked = some_or!(music_unlock_eligible(state, &row, now), continue);
        if !unlocked {
            if !has_locked_defaults {
                state.set_value(&path, json!({"progress":[0,1],"unlock":false}))?;
            }
            continue;
        }
        state.set_value(&path, json!({"progress":null,"unlock":true}))?;
        if row.str("UnlockType") == Some("Default") {
            defaults.push(id);
        } else {
            backgrounds.push(id);
        }
    }
    for ids in [defaults, backgrounds] {
        if !ids.is_empty() {
            messages.push(json!({"path":"buildingUnlockMusic", "payload":{"musicIdList":ids}}));
        }
    }
    Ok(())
}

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
) -> RuleResult {
    if formulas.is_empty() {
        return Ok(());
    }
    let baseline = ext::ext_get(state, FORMULAS_SEEN);
    let mut seen: BTreeSet<&str> = baseline
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut rooms = None;
    let mut rows = formulas
        .values()
        .filter(|f| !f.require_rooms.is_empty() || !f.require_stages.is_empty())
        .filter(|f| !seen.contains(f.formula_id.as_str()))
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
        if seen.insert(&f.formula_id) && baseline.is_some() {
            let name = package
                .record(ITEM_TABLE, ITEMS_CONTAINER, &f.item_id)
                .and_then(|row| row.str("Name"))
                .unwrap_or(&f.item_id);
            alerts.push(json!({"text":format!("加工站解锁新配方：{name}"),"param":[]}));
        }
    }
    if !baseline.as_ref().and_then(Value::as_array).is_some_and(|ids| {
        ids.iter().map(Value::as_str).eq(seen.iter().copied().map(Some))
    }) {
        ext::ext_set(state, FORMULAS_SEEN, json!(seen))?;
    }
    if !alerts.is_empty() {
        messages.push(json!({"path":"buildingUnlockWorkshopFormula","payload":{"alert":alerts}}));
    }
    Ok(())
}

fn refresh_pools(
    state: &mut PlayerState,
    pools: BTreeMap<String, String>,
    messages: &mut Vec<Value>,
) -> RuleResult {
    let baseline = ext::ext_get(state, POOLS_SEEN);
    // 只有同一槽位连续两次观察到非空奖池才能判定切池。
    let mut updates = BTreeSet::new();
    for (slot, pool) in &pools {
        let previous = baseline.as_ref().and_then(|value| value.get(slot)).and_then(Value::as_str);
        if previous.is_some_and(|old| !old.is_empty() && old != pool) {
            updates.insert(pool);
        }
    }
    let next = json!(pools);
    if baseline.as_ref() != Some(&next) {
        ext::ext_set(state, POOLS_SEEN, next)?;
    }
    for pool in updates {
        messages.push(json!({"path":"buildingRecyclePoolUpdate","payload":{"newPoolId":pool}}));
    }
    Ok(())
}
