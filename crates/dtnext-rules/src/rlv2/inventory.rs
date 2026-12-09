//! 对局属性及背包写入；奖励流程和主题规则复用这些操作。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

use super::content::roguelike_item_type;
use super::{
    caerula_archive, caerula_combat, caerula_progress, collection, run_counter_add, RLV2_DETAILS,
    RLV2_TABLE,
};

/// 分队 immediate_reward 落到 property（资源型物品 id 的后缀即资源名）。
pub(super) fn apply_resource_gain(property: &mut Value, item_id: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(obj) = property.as_object_mut() else {
        return;
    };
    let add_i64 = |obj: &mut Map<String, Value>, key: &str, amount: i64| {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur + amount));
    };
    if item_id.ends_with("_hpmax") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_hp") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "current", amount);
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_population") {
        if let Some(pop) = obj.get("population").and_then(Value::as_object).cloned() {
            let mut pop = pop;
            add_i64(&mut pop, "max", amount);
            obj.insert("population".into(), Value::Object(pop));
        }
    } else if item_id.ends_with("_squad_capacity") {
        add_i64(obj, "capacity", amount);
    } else if item_id.ends_with("_gold") {
        add_i64(obj, "gold", amount);
    } else if item_id.ends_with("_exp") {
        add_i64(obj, "exp", amount);
    } else if item_id.ends_with("_shield") {
        add_i64(obj, "shield", amount);
    }
}

/// 下一个槽位号：r_0/r_1（藏品，官方抓包首件是 r_0）、t_1/t_2（招募券，官方首张是 t_1）。
pub(super) fn next_slot_index<'a>(keys: impl Iterator<Item = &'a String>, prefix: &str, start: i64) -> String {
    let mut max: Option<i64> = None;
    for key in keys {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let Ok(num) = rest.parse::<i64>() else {
            continue;
        };
        max = Some(max.map_or(num, |cur: i64| cur.max(num)));
    }
    format!("{prefix}{}", max.map_or(start, |cur| cur + 1))
}

/// 玩家 property 子对象里的一个 i64 字段加值（字段缺失按 0）。
pub(super) fn add_property_i64(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    if let Some(obj) = player.get_mut("property").and_then(Value::as_object_mut) {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur.saturating_add(amount)));
    }
}

/// 玩家 property.hp 的 current/max 加值（先读后写，缺失子对象时不动）。
pub(super) fn add_hp(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let mut hp = hp;
    let cur = hp.get(key).and_then(Value::as_i64).unwrap_or(0);
    hp.insert(key.to_string(), json!(cur.saturating_add(amount)));
    if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
        prop.insert("hp".into(), Value::Object(hp));
    }
}

/// property.hp.current 夹到 hp.max（官方 addHp 之后 clampHpCurrent）。
pub(super) fn clamp_hp_current(player: &mut Value) {
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let max = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
    let cur = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
    if cur > max {
        let mut hp = hp;
        hp.insert("current".into(), json!(max));
        if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
            prop.insert("hp".into(), Value::Object(hp));
        }
    }
}

/// 当前对局背包 inventory 子对象（rlv2.current.inventory，缺失/坏形状时按官方空态补建）。
///
/// 注意：inv 与 player 是 current 下的兄弟节点（真实存档 current 键序为
/// player,record,map,inventory,game,troop,buff,module），不要写进 player 里。
pub(super) fn inventory_obj(current: &Value) -> Value {
    match current.get("inventory") {
        Some(inv) if inv.is_object() => inv.clone(),
        _ => json!({}),
    }
}

/// 藏品类物品入账：inventory.relic 的槽位 r_0/r_1/...（官方首件是 r_0）。
pub(super) fn add_inventory_relic(current: &mut Value, relic_id: &str, now: i64) {
    if relic_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut relics = inv
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relics.keys(), "r_", 0);
    relics.insert(
        index.clone(),
        json!({ "index": index, "id": relic_id, "count": 1, "ts": now }),
    );
    inv["relic"] = Value::Object(relics);
    current["inventory"] = inv;
}

pub(super) fn count_exploration_item(state: &mut PlayerState, theme: &str, count: i64) {
    if matches!(theme, "rogue_1" | "rogue_6")
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "exploring"]) == Some(1)
    {
        run_counter_add(state, &["items"], count);
    }
}

pub(super) fn gain_exploration_relic(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    theme: &str,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if !id.is_empty() {
        add_inventory_relic(current, id, now);
        if theme == "rogue_3" {
            super::sami_chaos::sync_vision_cap(current, pkg);
        }
        if theme == "rogue_2" && matches!(id, caerula_combat::SURVIVOR_CONTRACT | caerula_combat::BATTLE_KILL_RELIC) {
            caerula_combat::update_battle_layers(pkg, current, None);
        }
        if pkg.record(RLV2_TABLE, RLV2_DETAILS, theme).is_some_and(|detail| {
            roguelike_item_type(pkg, &detail, id).as_deref() == Some("RELIC")
        }) {
            collection::gain_item(state, pkg, now, "RELIC")?;
            if theme == "rogue_2" {
                caerula_progress::note_collectible(state, id)?;
                caerula_archive::gain_relic(state);
            }
        }
        count_exploration_item(state, theme, 1);
        if matches!(theme, "rogue_5" | "rogue_6") {
            run_counter_add(state, &["gainedRelics"], 1);
        }
        if theme == "rogue_5" && current["game"]["mode"] == "NORMAL" {
            run_counter_add(state, &["archive", "relic", id], 1);
        }
    }
    Ok(())
}

/// 机制物品计数（官方钥匙/战术道具/定制券等都记在 inventory.consumable[id]，有 0 下限）。
pub(super) fn consumable_add(current: &mut Value, item_id: &str, count: i64) {
    if item_id.is_empty() || count == 0 {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut consumable = inv
        .get("consumable")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = consumable.get(item_id).and_then(Value::as_i64).unwrap_or(0);
    consumable.insert(
        item_id.to_string(),
        json!(before.saturating_add(count).max(0)),
    );
    inv["consumable"] = Value::Object(consumable);
    current["inventory"] = inv;
}

/// 主动道具入账：官方商店抓包为 `inventory.trap` 单对象。
pub(super) fn add_active_tool(current: &mut Value, item_id: &str, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    inv["trap"] = json!({
        "index": item_id,
        "id": item_id,
        "count": 1,
        "ts": now,
    });
    current["inventory"] = inv;
}

/// 探索工具入账：`inventory.exploreTool` 的 e_0/e_1... 槽位（无官方商店样本，C）。
pub(super) fn add_explore_tool(current: &mut Value, item_id: &str, count: i64, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut tools = inv
        .get("exploreTool")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(tools.keys(), "e_", 0);
    tools.insert(
        index.clone(),
        json!({ "index": index, "id": item_id, "count": count, "ts": now }),
    );
    inv["exploreTool"] = Value::Object(tools);
    current["inventory"] = inv;
}
