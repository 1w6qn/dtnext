use dtnext_rules_core::prelude::*;
use super::content::roguelike_item_type;
use super::{
    rogue_2_archive, rogue_2_combat, rogue_2_progress, collection, run_counter_add, statistics,
};

pub(super) fn has_relic(current: &Value, id: &str) -> bool {
    current["inventory"]["relic"].object_values().any(|item| item.field_str("id") == Some(id))
}

pub(super) fn apply_resource_gain(property: &mut Value, detail: &Record<'_>, item_id: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let obj = some_or!(property.as_object_mut(), return);
    let constants = some_or!(detail.table("GameConst"), return);
    let is = |field| constants.nonempty_str(field) == Some(item_id);
    let add = |map: &mut Map<String, Value>, key: &str| {
        let next = map.field_i64(key).unwrap_or(0) + amount;
        map.insert(key.to_owned(), json!(next));
    };
    if is("HpItemId") || is("MaxHpItemId") {
        if let Some(hp) = obj.get_mut("hp").and_then(Value::as_object_mut) {
            if is("HpItemId") {
                add(hp, "current");
            }
            add(hp, "max");
        }
    } else if is("PopulationItemId") {
        if let Some(population) = obj.get_mut("population").and_then(Value::as_object_mut) {
            add(population, "max");
        }
    } else if let Some((_, key)) = [
        ("GoldItemId", "gold"), ("ExpItemId", "exp"),
        ("ShieldItemId", "shield"), ("SquadCapacityItemId", "capacity"),
    ].into_iter().find(|(field, _)| is(field)) {
        add(obj, key);
    }
}

// 162、484、1645 的 r_、t_、e_ 共用库存序号。消耗实例不回拨序号。
pub(super) fn inventory_index(state: &mut PlayerState, inventory: &Value, prefix: &str) -> RuleResult<String> {
    let path = &["rlv2", "run", "inventorySeq"];
    let next = crate::ext::ext_get_i64(state, path).unwrap_or_else(|| {
        ["relic", "recruit", "exploreTool"].into_iter()
            .flat_map(|field| inventory[field].object_entries())
            .filter_map(|(key, _)| key.split_once('_')?.1.parse::<i64>().ok())
            .max().map_or(0, |last| last + 1)
    });
    crate::ext::ext_set_i64(state, path, next + 1)?;
    Ok(format!("{prefix}{next}"))
}

pub(super) fn next_slot_index<'a>(keys: impl Iterator<Item = &'a String>, prefix: &str, start: i64) -> String {
    let max = keys.filter_map(|key| key.strip_prefix(prefix)?.parse::<i64>().ok()).max();
    format!("{prefix}{}", max.map_or(start, |cur| cur + 1))
}

pub(super) fn add_property_i64(player: &mut Value, key: &str, amount: i64) {
    add_field(player.get_mut("property"), key, amount);
}

pub(super) fn add_hp(player: &mut Value, key: &str, amount: i64) {
    add_field(player.pointer_mut("/property/hp"), key, amount);
}

fn add_field(target: Option<&mut Value>, key: &str, amount: i64) {
    if amount != 0 {
        if let Some(object) = target.and_then(Value::as_object_mut) {
            let value = object.field_i64(key).unwrap_or(0).saturating_add(amount);
            object.insert(key.to_owned(), json!(value));
        }
    }
}

pub(super) fn clamp_hp_current(player: &mut Value) {
    if let Some(hp) = player.pointer_mut("/property/hp").and_then(Value::as_object_mut) {
        let max = hp.field_i64("max").unwrap_or(0);
        if hp.field_i64("current").unwrap_or(0) > max {
            hp.insert("current".into(), json!(max));
        }
    }
}

fn inventory_field<'a>(current: &'a mut Value, key: &str) -> &'a mut Value {
    let inventory = &mut current["inventory"];
    if !inventory.is_object() {
        *inventory = json!({});
    }
    &mut inventory[key]
}

fn inventory_map<'a>(current: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    let field = inventory_field(current, key);
    if !field.is_object() {
        *field = json!({});
    }
    field.as_object_mut().expect("inventory map")
}

fn insert_item(
    state: &mut PlayerState, current: &mut Value, key: &str, prefix: &str, id: &str, count: i64, now: i64,
) -> RuleResult {
    if id.is_empty() {
        return Ok(());
    }
    let index = inventory_index(state, &current["inventory"], prefix)?;
    let item = json!({"index":index, "id":id, "count":count, "ts":now});
    inventory_map(current, key).insert(index, item);
    Ok(())
}

pub(super) fn add_inventory_relic(state: &mut PlayerState, current: &mut Value, id: &str, now: i64) -> RuleResult {
    insert_item(state, current, "relic", "r_", id, 1, now)
}

pub(super) fn gain_exploration_relic(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    theme: &str,
    id: &str,
    now: i64,
) -> RuleResult {
    if !id.is_empty() {
        let (archive_id, slot_id) = if matches!(theme, "rogue_3" | "rogue_4" | "rogue_5")
            && current["game"]["theme"].as_str() == Some(theme)
        {
            if let Some(effective) = super::content::resolve_relic_family(pkg, current, id) {
                if super::content::has_relic_family(pkg, current, id) {
                    return Ok(());
                }
                (super::content::base_relic_id(pkg, theme, id), effective)
            } else {
                (id, id)
            }
        } else {
            (id, id)
        };
        add_inventory_relic(state, current, slot_id, now)?;
        if theme == "rogue_3" {
            super::rogue_3_chaos::sync_vision_cap(current, pkg);
        }
        if theme == "rogue_2" && matches!(id, rogue_2_combat::SURVIVOR_CONTRACT | rogue_2_combat::BATTLE_KILL_RELIC) {
            rogue_2_combat::update_battle_layers(pkg, current, None);
        }
        if pkg.rogue_detail(theme).is_some_and(|detail| {
            roguelike_item_type(&detail, id) == Some("RELIC")
        }) {
            collection::gain_item(state, pkg, now, "RELIC")?;
            statistics::count_exploration_item(state, 1);
            if super::growth_bands::uses_authored_bands(theme) {
                run_counter_add(state, &["bandProgress", "relics"], 1);
            }
            super::monthly::note_item_gain(state, theme, id, 1);
            if matches!(theme, "rogue_2" | "rogue_3") {
                super::monthly::note_inventory_gain(state, pkg, &current["game"], "RELIC", 1)?;
            }
            if theme == "rogue_2" {
                rogue_2_progress::note_collectible(state, id)?;
                rogue_2_archive::gain_relic(state);
            }
        }
        if matches!(theme, "rogue_5" | "rogue_6") {
            run_counter_add(state, &["gainedRelics"], 1);
        }
        if theme == "rogue_5" && current["game"]["mode"] == "NORMAL" {
            run_counter_add(state, &["archive", "relic", archive_id], 1);
        }
    }
    Ok(())
}

pub(super) fn consumable_add(current: &mut Value, item_id: &str, count: i64) {
    if item_id.is_empty() || count == 0 {
        return;
    }
    let items = inventory_map(current, "consumable");
    let before = items.field_i64(item_id).unwrap_or(0);
    items.insert(item_id.to_owned(), json!(before.saturating_add(count).max(0)));
}

/// 主动道具入账：官方商店抓包为 `inventory.trap` 单对象。
pub(super) fn add_active_tool(current: &mut Value, item_id: &str, now: i64) {
    if item_id.is_empty() {
        return;
    }
    *inventory_field(current, "trap") = json!({
        "index": item_id, "id": item_id, "count": 1, "ts": now,
    });
}

pub(super) fn add_explore_tool(state: &mut PlayerState, current: &mut Value, id: &str, count: i64, now: i64) -> RuleResult {
    insert_item(state, current, "exploreTool", "e_", id, count, now)
}

pub(in crate::rlv2) mod layers {
    use dtnext_rules_core::prelude::*;

    use crate::rlv2::{content, RelicBuff};

    pub(in crate::rlv2) fn bump_layer(current: &mut Value, slot: &str, buff: &RelicBuff, delta: i64) -> i64 {
        let layer = &mut current["inventory"]["relic"][slot]["layer"];
        let old = layer.as_i64().unwrap_or_else(|| buff.num("init").unwrap_or_default() as i64);
        let cap = buff.num("max").map_or(i64::MAX, |max| max as i64).max(0);
        let next = old.saturating_add(delta).clamp(0, cap);
        *layer = json!(next);
        next
    }

    /// Held, unspent relic instances are the owners of their authored counters.
    /// Collect changes first: dispatch borrows the current run.
    pub(in crate::rlv2) fn advance(
        pkg: &Package, current: &mut Value, theme: &str, key: &str,
        mut delta: impl FnMut(&str, &RelicBuff) -> Option<i64>,
    ) -> bool {
        let changes: Vec<_> = content::active_relic_buffs(pkg, current, theme)
            .filter_map(|(slot, buffs)| {
                let buff = buffs.iter().find(|buff| buff.key == key)?;
                let cap = buff.num("max").filter(|n| n.is_finite() && *n >= 0.0)? as i64;
                let step = delta(slot, buff).filter(|step| *step != 0)?;
                let layer = &current["inventory"]["relic"][slot]["layer"];
                let old = layer.as_i64().filter(|n| *n >= 0)
                    .unwrap_or_else(|| buff.num("init").unwrap_or_default() as i64).clamp(0, cap);
                let next = old.saturating_add(step).clamp(0, cap);
                (old != next).then_some((slot.as_str().to_owned(), next))
            }).collect();
        for (slot, next) in &changes {
            current["inventory"]["relic"][slot]["layer"] = json!(next);
        }
        !changes.is_empty()
    }
}
