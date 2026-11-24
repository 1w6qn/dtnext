use crate::rlv2::*;
use std::collections::{BTreeMap, BTreeSet};

const SKY_UNLOCK: i64 = 1;
const SKY_CLOSE: i64 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Feishi,
    Jinxi,
}

#[derive(Clone, Copy)]
struct NodeKind {
    name: &'static str,
    value: i64,
}

const ORIGIN: NodeKind = NodeKind {
    name: "ORIGIN",
    value: 1,
};
const BATTLE: NodeKind = NodeKind {
    name: "BATTLE",
    value: 2,
};
const TRIAL_GATE: NodeKind = NodeKind {
    name: "TRIAL_GATE",
    value: 4,
};
const INCIDENT: NodeKind = NodeKind {
    name: "INCIDENT",
    value: 8,
};
const TREASURE: NodeKind = NodeKind {
    name: "TREASURE",
    value: 16,
};
const SHOP: NodeKind = NodeKind {
    name: "SHOP",
    value: 32,
};
const SACRIFICE: NodeKind = NodeKind {
    name: "SACRIFICE",
    value: 64,
};
const ENTERTAINMENT: NodeKind = NodeKind {
    name: "ENTERTAINMENT",
    value: 128,
};
const MARKET: NodeKind = NodeKind {
    name: "MARKET",
    value: 256,
};
const INCIDENT_BOSS_ONLY: NodeKind = NodeKind {
    name: "INCIDENT_BOSS_ONLY",
    value: 2048,
};

// PRTS 快照未收录该布局权重；此分布复用本地参考实现，属于待实测确认的行为。
const FEISHI_WEIGHTS: [(NodeKind, usize); 8] = [
    (BATTLE, 30),
    (TRIAL_GATE, 22),
    (INCIDENT, 16),
    (TREASURE, 10),
    (SHOP, 6),
    (SACRIFICE, 4),
    (ENTERTAINMENT, 4),
    (MARKET, 3),
];

// TELEPORT 选项到区域类型按 rogue_5 choice id 推导，尚无对应客户端抓包确认。
fn choice_zone(choice: &str) -> Option<(&'static str, Layout)> {
    match choice {
        "choice_ro5_portal1_2"
        | "choice_ro5_portal3_3"
        | "choice_ro5_portal4_3"
        | "choice_ro5_portal5_3"
        | "choice_ro5_portal6_3"
        | "choice_ro5_res5a_4"
        | "choice_ro5_res5a_5"
        | "choice_ro5_rest1_10"
        | "choice_ro5_rest2_10"
        | "choice_ro5_rest3_10"
        | "choice_ro5_rest4_10"
        | "choice_ro5_spband_23"
        | "choice_ro5_spband_28"
        | "choice_ro5_spband_41"
        | "choice_ro5_spband_44" => Some(("zone_sky_1", Layout::Feishi)),
        "choice_ro5_portal2_3" | "choice_ro5_portalboss_3" => Some(("zone_sky_2", Layout::Jinxi)),
        "choice_ro5_portalcopper_3" => Some(("zone_sky_3", Layout::Feishi)),
        _ => None,
    }
}

pub(super) fn entry_supported(choice: &str) -> bool {
    choice_zone(choice).is_some()
}

fn is_repeatable(kind: NodeKind) -> bool {
    matches!(kind.name, "SHOP" | "SACRIFICE" | "ENTERTAINMENT" | "MARKET")
}

fn node_key(x: i64, y: i64) -> String {
    (x * 100 + y).to_string()
}

fn weighted_kind(rng: &mut SeededRng) -> NodeKind {
    let total: usize = FEISHI_WEIGHTS.iter().map(|(_, weight)| *weight).sum();
    let mut roll = (rng.next_f64() * total as f64) as usize;
    for (kind, weight) in FEISHI_WEIGHTS {
        if roll < weight {
            return kind;
        }
        roll -= weight;
    }
    BATTLE
}

fn shuffled<T>(values: &mut [T], rng: &mut SeededRng) {
    for index in (1..values.len()).rev() {
        let other = (rng.next_f64() * (index + 1) as f64) as usize;
        values.swap(index, other.min(index));
    }
}

fn sky_subtypes(pkg: &Package, sky_data: &Record<'_>) -> BTreeMap<String, Vec<i64>> {
    let mut out = BTreeMap::<String, Vec<i64>>::new();
    let Some(rows) = sky_data.list("SubTypeData") else {
        return out;
    };
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
        let (Some(kind), Some(subtype)) = (row.i64("EvtType"), row.i64("SubTypeId")) else {
            continue;
        };
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeSkyZoneNodeType", kind) {
            out.entry(name.to_owned()).or_default().push(subtype);
        }
    }
    out
}

fn build_sky_node(
    kind: NodeKind,
    state: i64,
    subtypes: &BTreeMap<String, Vec<i64>>,
    rng: &mut SeededRng,
) -> Value {
    let options = subtypes.get(kind.name).map(Vec::as_slice).unwrap_or(&[]);
    let subtype = if options.is_empty() {
        0
    } else {
        options[(rng.next_f64() * options.len() as f64) as usize]
    };
    json!({
        "state": state,
        "type": kind.value,
        "sceneSubType": subtype,
        "battleProgress": [],
        "shopIsEmpty": false,
        "shopGoodIds": [],
        "shopRefreshShow": false,
        "shopRefreshCnt": 0,
        "shopRefreshCost": 0,
        "evtType": kind.name,
        "repeatable": is_repeatable(kind),
    })
}

fn layout_kinds(
    layout: Layout,
    columns: i64,
    rng: &mut SeededRng,
) -> Result<BTreeMap<i64, NodeKind>, RuleError> {
    let (width, start_x, start_y) = match layout {
        Layout::Feishi => (columns, 4, 3),
        Layout::Jinxi => (5, 1, 3),
    };
    if width < start_x {
        return Err(RuleError::internal("岁兽残识列数不符合内容包配置"));
    }

    let mut kinds = BTreeMap::new();
    let mut drop = BTreeSet::new();
    if layout == Layout::Feishi {
        drop.extend([(1, 1), (width, 1), (1, 5)]);
    }

    let mut pending = Vec::new();
    if layout == Layout::Jinxi {
        pending.extend(std::iter::repeat(TRIAL_GATE).take(12));
        pending.extend(std::iter::repeat(BATTLE).take(7));
        pending.extend(std::iter::repeat(INCIDENT).take(2));
        pending.extend([MARKET, SACRIFICE, SHOP]);
    } else {
        pending.extend([INCIDENT_BOSS_ONLY, MARKET, SHOP, SACRIFICE]);
        let inner_slots = (2..width)
            .flat_map(|x| (1..=5).map(move |y| (x, y)))
            .filter(|&(x, y)| (x, y) != (start_x, start_y))
            .count();
        while pending.len() < inner_slots {
            pending.push(weighted_kind(rng));
        }
    }
    shuffled(&mut pending, rng);

    let mut next_kind = 0;
    for x in 1..=width {
        for y in 1..=5 {
            if drop.contains(&(x, y)) {
                continue;
            }
            let key = x * 100 + y;
            if (x, y) == (start_x, start_y) {
                kinds.insert(key, ORIGIN);
                continue;
            }
            let kind = if layout == Layout::Feishi && (x == 1 || x == width) {
                TREASURE
            } else {
                let kind = pending.get(next_kind).copied().unwrap_or(TREASURE);
                next_kind += 1;
                kind
            };
            kinds.insert(key, kind);
        }
    }
    if layout == Layout::Feishi {
        let decision = kinds.iter().find(|(_, kind)| kind.name == INCIDENT_BOSS_ONLY.name).map(|(&key, _)| key);
        if let Some(decision) = decision.filter(|key| {
            (*key / 100 - start_x).abs() + (*key % 100 - start_y).abs() < 2
        }) {
            let far = (start_x + 2) * 100 + start_y;
            if let Some(other) = kinds.get(&far).copied() {
                kinds.insert(decision, other);
                kinds.insert(far, INCIDENT_BOSS_ONLY);
            }
        }
        // 是非境入口只给 3 点基础烛火；保留一处可达的早期易与供收集无封长盒。
        let shop = kinds.iter().find(|(_, kind)| kind.name == SHOP.name).map(|(&key, _)| key);
        let near = start_x * 100 + start_y + 1;
        if let (Some(shop), Some(other)) = (shop, kinds.get(&near).copied()) {
            kinds.insert(shop, other);
            kinds.insert(near, SHOP);
        }
    }
    Ok(kinds)
}

fn next_zone_key(current: &Value, sky: &Value, zone_id: &str) -> Result<i64, RuleError> {
    for zones in [sky.get("zones"), current.pointer("/map/zones")]
        .into_iter()
        .flatten()
    {
        let Some(zones) = zones.as_object() else {
            continue;
        };
        if let Some((key, _)) = zones
            .iter()
            .find(|(_, zone)| zone.get("id").and_then(Value::as_str) == Some(zone_id))
        {
            if let Ok(index) = key.parse::<i64>() {
                return Ok(index);
            }
        }
    }

    let mut max_key = 8_i64;
    for zones in [sky.get("zones"), current.pointer("/map/zones")]
        .into_iter()
        .flatten()
    {
        if let Some(zones) = zones.as_object() {
            for key in zones.keys() {
                if let Ok(index) = key.parse::<i64>() {
                    max_key = max_key.max(index);
                }
            }
        }
    }
    max_key
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("岁兽残识区域索引溢出"))
}

fn map_node(index: i64, nodes: &BTreeMap<i64, NodeKind>) -> Value {
    let x = index / 100;
    let y = index % 100;
    let next = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(|(nx, ny)| nodes.contains_key(&(nx * 100 + ny)))
        .map(|(nx, ny)| json!({ "x": nx, "y": ny }))
        .collect::<Vec<_>>();
    let kind = nodes
        .get(&index)
        .map(|kind| match kind.name {
            "BATTLE" => 1,
            "BATTLE_HARD" => 2,
            "INCIDENT" | "INCIDENT_BOSS_ONLY" => 32,
            "TREASURE" => 64,
            "SHOP" | "MARKET" => 8,
            "SACRIFICE" => 1024,
            "ENTERTAINMENT" => 128,
            _ => 0,
        })
        .unwrap_or(0);
    json!({
        "index": index.to_string(),
        "pos": { "x": x, "y": y },
        "next": next,
        "type": kind,
        "visibility": 0,
        "refresh": { "usedCount": 0, "count": 99, "cost": 1 },
    })
}

fn make_zones(
    zone_id: &str,
    zone_key: i64,
    layout: Layout,
    columns: i64,
    stored_ap: i64,
    subtypes: &BTreeMap<String, Vec<i64>>,
    rng: &mut SeededRng,
) -> Result<(Value, Value, i64), RuleError> {
    let kinds = layout_kinds(layout, columns, rng)?;
    let (start_x, start_y) = match layout {
        Layout::Feishi => (4, 3),
        Layout::Jinxi => (1, 3),
    };
    let origin = start_x * 100 + start_y;
    let mut sky_nodes = Map::new();
    let mut map_nodes = Map::new();
    for (&index, &kind) in &kinds {
        let state = if index == origin {
            SKY_UNLOCK
        } else if (index / 100 - start_x).abs() + (index % 100 - start_y).abs() == 1 {
            SKY_UNLOCK
        } else {
            0
        };
        sky_nodes.insert(
            index.to_string(),
            build_sky_node(kind, state, subtypes, rng),
        );
        map_nodes.insert(index.to_string(), map_node(index, &kinds));
    }

    let (left_pad, right_pad) = if layout == Layout::Feishi {
        (1, 1)
    } else {
        (0, 0)
    };
    let sky_zone = json!({
        "id": zone_id,
        "ap": stored_ap.max(0),
        "nodes": sky_nodes,
        "mapExPad": { "left": left_pad, "right": right_pad },
    });
    let map_zone = json!({
        "id": zone_id,
        "index": zone_key,
        "nodes": map_nodes,
        "variation": [],
        "type": "SP",
    });
    Ok((sky_zone, map_zone, origin))
}

fn stored_ap(current: &mut Value, item_id: &str) -> i64 {
    let Some(consumables) = current
        .pointer_mut("/inventory/consumable")
        .and_then(Value::as_object_mut)
    else {
        return 0;
    };
    let amount = consumables
        .get(item_id)
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    consumables.insert(item_id.to_string(), json!(0));
    amount
}

pub(in crate::rlv2) fn enter(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
) -> Result<(), RuleError> {
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_5") {
        return Err(RuleError::bad_request("岁兽残识仅适用于岁的界园志异"));
    }
    let (zone_id, layout) =
        choice_zone(choice).ok_or_else(|| RuleError::bad_request("该选项不是岁兽残识入口"))?;
    if detail.table("GameConst").is_none() {
        return Err(RuleError::internal("岁的界园志异区域数据缺失"));
    }
    let module = pkg
        .record(RLV2_TABLE, RLV2_MODULES, "rogue_5")
        .and_then(|record| record.table("Sky"))
        .ok_or_else(|| RuleError::internal("岁兽残识模块数据缺失"))?;
    let constants = module.table("ModuleConsts");
    let columns = constants
        .and_then(|record| record.i64("SkyMaxColumns"))
        .unwrap_or(7);
    let ap_item = constants
        .and_then(|record| record.str("SkyApItemId"))
        .unwrap_or("rogue_5_sky_ap")
        .to_string();
    let subtypes = sky_subtypes(pkg, &module);

    let sky = current
        .pointer("/module/sky")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前对局没有岁兽残识模块"))?;
    let zone_key = next_zone_key(current, &sky, zone_id)?;
    let return_zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("当前来源区域无效"))?;
    let return_position = player
        .pointer("/cursor/position")
        .and_then(|position| {
            Some(position.get("x")?.as_i64()? * 100 + position.get("y")?.as_i64()?)
        })
        .ok_or_else(|| RuleError::bad_request("当前来源位置无效"))?;
    let ap = current
        .pointer("/inventory/consumable")
        .and_then(|items| items.get(&ap_item))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let mut rng = SeededRng::new(seed(
        now,
        "rogue_5",
        &format!("sky|{choice}|{zone_id}|{zone_key}"),
    ));
    let (bonus, reveal) = super::super::training_effects::sky_bonus(state, current);
    let (mut sky_zone, map_zone, origin) = make_zones(
        zone_id, zone_key, layout, columns, ap.saturating_add(bonus), &subtypes, &mut rng,
    )?;
    if reveal {
        if let Some(nodes) = sky_zone["nodes"].as_object_mut() {
            let hidden: Vec<_> = nodes.iter().filter(|(_, node)| node["state"].as_i64() == Some(0))
                .map(|(id, _)| id.clone()).collect();
            if !hidden.is_empty() {
                let index = (rng.next_f64() * hidden.len() as f64) as usize;
                nodes.get_mut(&hidden[index]).expect("hidden sky node")["state"] = json!(SKY_UNLOCK);
            }
        }
    }
    if bonus > 0 {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "trainingSkyBonus"], 1)?;
    }

    let mut current_candidate = current.clone();
    let mut player_candidate = player.clone();
    let amount = stored_ap(&mut current_candidate, &ap_item);
    if amount != ap {
        return Err(RuleError::internal("岁兽残识烛火状态读取不一致"));
    }
    current_candidate["module"]["sky"]["zones"][zone_key.to_string()] = sky_zone;
    current_candidate["module"]["sky"]["activeZone"] = json!(zone_key);
    current_candidate["module"]["sky"]["curNode"] = json!(origin);
    current_candidate["module"]["sky"]["returnZone"] = json!(return_zone);
    current_candidate["module"]["sky"]["returnNode"] = json!(return_position.to_string());
    let enters = current_candidate
        .pointer("/module/sky/enterCount")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    current_candidate["module"]["sky"]["enterCount"] = json!(enters + 1);
    current_candidate["map"]["zones"][zone_key.to_string()] = map_zone;

    let cursor = player_candidate
        .get_mut("cursor")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    cursor.insert("zone".into(), json!(zone_key));
    cursor.insert(
        "position".into(),
        json!({ "x": origin / 100, "y": origin % 100 }),
    );

    *current = current_candidate;
    *player = player_candidate;
    Ok(())
}

fn sky_node_mut<'a>(
    current: &'a mut Value,
    zone: i64,
    index: &str,
) -> Result<Option<&'a mut Value>, RuleError> {
    let zone_key = zone.to_string();
    let is_special = current
        .pointer(&format!("/map/zones/{zone_key}/type"))
        .and_then(Value::as_str)
        == Some("SP")
        && current
            .pointer(&format!("/module/sky/zones/{zone_key}"))
            .is_some();
    if !is_special {
        return Ok(None);
    }
    let node = current
        .pointer_mut(&format!("/module/sky/zones/{zone_key}/nodes/{index}"))
        .ok_or_else(|| RuleError::bad_request("岁兽残识节点不存在"))?;
    Ok(Some(node))
}

pub(in crate::rlv2) fn visit(current: &mut Value, zone: i64, index: &str) -> Result<(), RuleError> {
    if sky_node_mut(current, zone, index)?.is_none() {
        return Ok(());
    }
    let Some(node_id) = index.parse::<i64>().ok() else {
        return Err(RuleError::bad_request("岁兽残识节点索引无效"));
    };
    let zone_key = zone.to_string();
    let ap = current
        .pointer(&format!("/module/sky/zones/{zone_key}/ap"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if ap <= 0 {
        return Err(RuleError::bad_request("岁兽残识烛火不足"));
    }
    let state = current
        .pointer(&format!("/module/sky/zones/{zone_key}/nodes/{index}/state"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if state == 0 || state == SKY_CLOSE {
        return Err(RuleError::bad_request("岁兽残识节点当前不可进入"));
    }

    if let Some(previous_node) = current
        .pointer(&format!("/module/sky/curNode"))
        .and_then(Value::as_i64)
        .filter(|old| *old != node_id)
    {
        finish(current, zone, &previous_node.to_string())?;
    }
    current["module"]["sky"]["zones"][&zone_key]["ap"] = json!(ap - 1);
    current["module"]["sky"]["curNode"] = json!(node_id);
    if let Some(node) = current.pointer_mut(&format!("/module/sky/zones/{zone_key}/nodes/{index}"))
    {
        node["state"] = json!(SKY_UNLOCK);
    }

    let x = node_id / 100;
    let y = node_id % 100;
    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
        let neighbor = node_key(nx, ny);
        if let Some(node) =
            current.pointer_mut(&format!("/module/sky/zones/{zone_key}/nodes/{neighbor}"))
        {
            if node.get("state").and_then(Value::as_i64).unwrap_or(0) == 0 {
                node["state"] = json!(SKY_UNLOCK);
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn finish(
    current: &mut Value,
    zone: i64,
    index: &str,
) -> Result<(), RuleError> {
    let Some(node) = sky_node_mut(current, zone, index)? else {
        return Ok(());
    };
    node["state"] = if node
        .get("repeatable")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        json!(SKY_UNLOCK)
    } else {
        json!(SKY_CLOSE)
    };
    Ok(())
}

pub(in crate::rlv2) fn leave(
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    let zone_key = zone.to_string();
    let active_zone = current
        .pointer("/module/sky/activeZone")
        .and_then(Value::as_i64);
    let is_special = current
        .pointer(&format!("/map/zones/{zone_key}/type"))
        .and_then(Value::as_str)
        == Some("SP")
        && active_zone == Some(zone);
    if !is_special {
        return Ok(false);
    }

    if let Some(node) = current
        .pointer("/module/sky/curNode")
        .and_then(Value::as_i64)
    {
        finish(current, zone, &node.to_string())?;
    }
    let return_zone = current
        .pointer("/module/sky/returnZone")
        .and_then(Value::as_i64);
    let return_node = current
        .pointer("/module/sky/returnNode")
        .and_then(Value::as_str)
        .and_then(|node| node.parse::<i64>().ok());
    if let (Some(return_zone), Some(return_node)) = (return_zone, return_node) {
        if let Some(cursor) = player.pointer_mut("/cursor").and_then(Value::as_object_mut) {
            cursor.insert("zone".into(), json!(return_zone));
            cursor.insert(
                "position".into(),
                json!({ "x": return_node / 100, "y": return_node % 100 }),
            );
        }
    }

    current["module"]["sky"]["zones"][&zone_key]["ap"] = json!(0);
    current["module"]["sky"]["activeZone"] = Value::Null;
    current["module"]["sky"]["curNode"] = Value::Null;
    current["module"]["sky"]["returnZone"] = json!(0);
    current["module"]["sky"]["returnNode"] = Value::Null;
    Ok(true)
}
