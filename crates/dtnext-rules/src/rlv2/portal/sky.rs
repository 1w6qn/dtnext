use crate::rlv2::*;
use std::collections::{BTreeMap, BTreeSet};

const SKY_UNLOCK: i64 = 1;
const SKY_CLOSE: i64 = 3;
const AP_ITEM: &str = "rogue_5_sky_ap";
const ENTRY: &[&str] = &["rlv2", "run", "sky", "entry"];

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
const BATTLE_HARD: NodeKind = NodeKind {
    name: "BATTLE_HARD",
    value: 512,
};
const TRIAL_GATE: NodeKind = NodeKind {
    name: "TRIAL_GATE",
    value: 4,
};
const INCIDENT: NodeKind = NodeKind {
    name: "INCIDENT",
    value: 8,
};
const INCIDENT_BOSS: NodeKind = NodeKind {
    name: "INCIDENT_BOSS",
    value: 1024,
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
const KINDS: [NodeKind; 12] = [
    ORIGIN, BATTLE, BATTLE_HARD, TRIAL_GATE, INCIDENT, INCIDENT_BOSS, INCIDENT_BOSS_ONLY,
    TREASURE, SHOP, SACRIFICE, ENTERTAINMENT, MARKET,
];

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

fn choice_zone(choice: &str) -> Option<(&'static str, Layout)> {
    match choice {
        "choice_ro5_portal1_2"
        | "choice_ro5_portal2_3"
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
        "choice_ro5_portalboss_3" => Some(("zone_sky_2", Layout::Jinxi)),
        "choice_ro5_portalcopper_3" => Some(("zone_sky_3", Layout::Feishi)),
        _ => None,
    }
}

pub(super) fn entry_supported(choice: &str) -> bool {
    choice_zone(choice).is_some()
}

fn is_repeatable(kind: i64) -> bool {
    [SHOP, SACRIFICE, ENTERTAINMENT, MARKET]
        .iter()
        .any(|repeatable| repeatable.value == kind)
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
    let described: Vec<_> = options.iter().copied().filter(|subtype| *subtype > 0).collect();
    let options = if described.is_empty() { options } else { &described };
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
    })
}

fn layout_kinds(
    layout: Layout,
    columns: i64,
    challenge: &str,
    rng: &mut SeededRng,
) -> Result<BTreeMap<i64, NodeKind>, RuleError> {
    let (width, start_x, start_y) = match layout {
        Layout::Feishi if challenge == "rogue_5_challenge_04" => (5, 4, 3),
        Layout::Feishi => (columns, 4, 3),
        Layout::Jinxi => (5, 1, 3),
    };
    if width < start_x {
        return Err(RuleError::internal("岁兽残识列数不符合内容包配置"));
    }

    let mut kinds = BTreeMap::new();
    let mut drop = BTreeSet::new();
    if layout == Layout::Feishi && !matches!(challenge, "rogue_5_challenge_04" | "rogue_5_challenge_09") {
        drop.extend([(1, 1), (width, 1), (1, 5)]);
    }

    let mut pending = Vec::new();
    if layout == Layout::Jinxi {
        pending.extend(std::iter::repeat(TRIAL_GATE).take(12));
        pending.extend(std::iter::repeat(BATTLE_HARD).take(7));
        pending.extend(std::iter::repeat(INCIDENT).take(2));
        pending.extend([MARKET, SACRIFICE, SHOP]);
    } else {
        pending.extend([INCIDENT_BOSS_ONLY, INCIDENT_BOSS, MARKET, SHOP, SACRIFICE, BATTLE]);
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
        // 是非境入口只给 3 点基础烛火；保留一处可达的早期易与供收集无封长盒。
        let shop = kinds.iter().find(|(_, kind)| kind.name == SHOP.name).map(|(&key, _)| key);
        let near = start_x * 100 + start_y + 1;
        if let (Some(shop), Some(other)) = (shop, kinds.get(&near).copied()) {
            kinds.insert(shop, other);
            kinds.insert(near, SHOP);
        }
        for special in [INCIDENT_BOSS_ONLY, INCIDENT_BOSS] {
            let near = kinds.iter().find_map(|(&key, kind)| {
                (kind.value == special.value
                    && (key / 100 - start_x).abs() + (key % 100 - start_y).abs() < 2)
                    .then_some(key)
            });
            let far = kinds.iter().find_map(|(&key, kind)| {
                ((2..width).contains(&(key / 100))
                    && (key / 100 - start_x).abs() + (key % 100 - start_y).abs() >= 2
                    && ![INCIDENT_BOSS_ONLY.value, INCIDENT_BOSS.value].contains(&kind.value))
                    .then_some((key, *kind))
            });
            if let (Some(near), Some((far, other))) = (near, far) {
                kinds.insert(near, other);
                kinds.insert(far, special);
            }
        }
    }
    if layout == Layout::Feishi {
        for kind in kinds.values_mut() {
            let replace = match challenge {
                "rogue_5_challenge_02" => kind.value == SACRIFICE.value,
                "rogue_5_challenge_04" => [BATTLE.value, TRIAL_GATE.value].contains(&kind.value),
                _ => false,
            };
            if replace {
                *kind = TREASURE;
            }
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
            "INCIDENT" | "INCIDENT_BOSS" | "INCIDENT_BOSS_ONLY" | "TRIAL_GATE" | "MARKET" => 32,
            "TREASURE" => 64,
            "SHOP" => 8,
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
        "refresh": { "usedCount": 0, "count": 0, "cost": 0 },
    })
}

fn make_zones(
    zone_id: &str,
    zone_key: i64,
    layout: Layout,
    columns: i64,
    challenge: &str,
    detail: &Record<'_>,
    subtypes: &BTreeMap<String, Vec<i64>>,
    rng: &mut SeededRng,
) -> Result<(Value, Value, Value), RuleError> {
    let kinds = layout_kinds(layout, columns, challenge, rng)?;
    let (start_x, start_y) = match layout {
        Layout::Feishi => (4, 3),
        Layout::Jinxi => (1, 3),
    };
    let origin = start_x * 100 + start_y;
    let mut sky_nodes = Map::new();
    let mut map_nodes = Map::new();
    let mut scenes = Map::new();
    let stages = |ids: &[&str]| {
        let mut available: Vec<_> = ids
            .iter()
            .map(|id| format!("ro5_sv_{id}"))
            .filter(|id| scrap::row(detail, "Stages", id).is_some())
            .collect();
        shuffled(&mut available, rng);
        available
    };
    let mut stages = stages;
    let mut special = stages(&["1", "10", "11", "12"]).into_iter().next();
    let stages = match layout {
        Layout::Feishi => stages(&["2", "3", "4", "5", "6", "7", "8", "9", "13", "14", "15"]),
        Layout::Jinxi => stages(&["1_b", "2_b", "3_b", "5_b", "6_b", "7_b", "8_b", "9_b", "10_b"]),
    };
    let mut regular = stages.iter().cycle();
    let mut ending_gate = None;
    for (&index, &kind) in &kinds {
        let state = if index == origin {
            SKY_CLOSE
        } else if (index / 100 - start_x).abs() + (index % 100 - start_y).abs() == 1 {
            SKY_UNLOCK
        } else {
            0
        };
        let node = build_sky_node(kind, state, subtypes, rng);
        let subtype = node["sceneSubType"].as_i64().unwrap_or_default();
        let mut map_node = map_node(index, &kinds);
        if matches!(kind.name, "BATTLE" | "BATTLE_HARD") {
            let stage = match layout {
                Layout::Feishi => special.take().or_else(|| regular.next().cloned()),
                Layout::Jinxi => regular.next().cloned(),
            }
            .ok_or_else(|| RuleError::internal("岁兽残识关卡内容包缺失"))?;
            map_node["stage"] = json!(stage);
        } else {
            let scene = match kind.name {
                "TRIAL_GATE" if layout == Layout::Jinxi => Some("scene_ro5_lokksp_enter".to_owned()),
                "TRIAL_GATE" => {
                    let stems = ["12", "13", "14", "23", "24", "34", "16", "26", "36", "46", "56"];
                    let variant = rng_below(rng, stems.len());
                    let scene = format!("scene_ro5_lokk{}_enter", stems[variant]);
                    if zone_id == "zone_sky_1" && ending_gate.is_none() {
                        ending_gate = Some(index.to_string());
                    }
                    Some(scene)
                }
                "TREASURE" => Some(format!("scene_ro5_trash{}_enter", if subtype == 6 { 0 } else { subtype.max(1) })),
                "ENTERTAINMENT" => Some(format!("scene_ro5_ent{}_enter", match subtype { 1 => 2, 2 => 3, _ => 1 })),
                "MARKET" if layout == Layout::Jinxi => Some("scene_ro5_marketsp_enter".to_owned()),
                "MARKET" => Some("scene_ro5_market_enter".to_owned()),
                "SACRIFICE" => Some("scene_ro5_sacrifice1_enter".to_owned()),
                "INCIDENT_BOSS" => Some(if rng_below(rng, 2) == 0 { "scene_ro5_double4b_enter" } else { "scene_ro5_double6b_enter" }.to_owned()),
                "INCIDENT" | "INCIDENT_BOSS_ONLY" => {
                    let scenes = [1, 4, 5, 7, 8, 11];
                    Some(format!("scene_ro5_heaven{}_enter", scenes[rng_below(rng, scenes.len())]))
                }
                _ => None,
            };
            if let Some(scene) = scene.filter(|scene| scrap::row(detail, "ChoiceScenes", scene).is_some()) {
                scenes.insert(index.to_string(), json!(scene));
            }
        }
        sky_nodes.insert(index.to_string(), node);
        map_nodes.insert(index.to_string(), map_node);
    }

    let (left_pad, right_pad) = if layout == Layout::Feishi {
        (1, 1)
    } else {
        (0, 0)
    };
    let sky_zone = json!({
        "id": zone_id,
        "ap": 0,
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
    Ok((sky_zone, map_zone, json!({"origin": origin, "scenes": scenes, "endingGate": ending_gate})))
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

fn zone_path(zone: i64) -> String {
    format!("/module/sky/zones/{zone}")
}

pub(in crate::rlv2) fn is_zone(current: &Value, zone: i64) -> bool {
    current.pointer(&zone_path(zone)).is_some()
}

pub(in crate::rlv2) fn node_kind(current: &Value, zone: i64, index: &str) -> Option<&'static str> {
    let kind = current.pointer(&format!("{}/nodes/{index}/type", zone_path(zone)))?.as_i64()?;
    KINDS.into_iter().find(|entry| entry.value == kind).map(|entry| entry.name)
}

fn revealed(zone: &Value) -> i64 {
    zone["nodes"].as_object().map_or(0, |nodes| {
        nodes.values().filter(|node| {
            node["type"].as_i64() != Some(ORIGIN.value)
                && node["state"].as_i64().unwrap_or_default() != 0
        }).count() as i64
    })
}

pub(in crate::rlv2) fn origin_zone(state: &mut PlayerState) -> Option<i64> {
    crate::ext::ext_get(state, ENTRY)?.get("zone")?.as_i64()
}

fn zone_meta(state: &mut PlayerState, zone: i64) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "run", "sky", "maps", &zone.to_string()])
}

pub(in crate::rlv2) fn scene(state: &mut PlayerState, zone: i64, index: &str) -> Option<String> {
    zone_meta(state, zone)?.get("scenes")?.get(index)?.as_str().map(str::to_owned)
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (stem, branch) = scene.strip_prefix("scene_ro5_")?.rsplit_once('_')?;
    let options: &[u8] = match (stem, branch) {
        ("lokk12" | "lokk13" | "lokk14", "enter") => &[1, 3, 4, 6],
        ("lokk23" | "lokk24" | "lokk34", "enter") => &[2, 3, 4, 6],
        ("lokk12" | "lokk13" | "lokk14", "1") => &[2],
        ("lokk23" | "lokk24" | "lokk34", "1") => &[1],
        ("lokk12" | "lokk13" | "lokk14" | "lokk23" | "lokk24" | "lokk34", "3") => &[5],
        ("lokksp", "enter") => &[1, 2, 3],
        ("marketsp", "enter") => &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 20],
        ("marketsp", "2" | "3" | "4" | "5" | "6") => &[13],
        ("market", "1" | "3" | "4" | "5" | "6" | "7") => &[8, 9, 10, 11, 12, 13, 14],
        ("sacrifice1", "enter") => &[1, 5],
        ("ent1", "enter") => &[1, 6],
        ("ent1", "1") => &[2],
        ("ent1", "2") => &[3],
        ("ent1", "3") => &[4],
        ("ent1", "4") => &[5],
        ("ent1", "5") => &[8],
        ("ent2", "enter") => &[1, 2, 3],
        ("ent3", "enter") => &[1, 2],
        ("ent3", "2") => &[3, 4, 5],
        ("ent3", "3") => &[6],
        ("ent3", "6") => &[10],
        ("heaven1", "enter") => &[1, 2, 4, 5, 7],
        ("heaven1", "2") => &[3, 6],
        ("heaven4", "enter") => &[1],
        ("heaven4", "1") => &[2, 3, 4, 5, 6, 12, 13],
        ("heaven5", "enter") => &[1, 2],
        ("heaven5", "2") => &[3, 5, 6, 9],
        ("heaven5", "3") => &[4],
        ("heaven5", "5") => &[7],
        ("heaven5", "7") => &[8],
        ("heaven7", "enter") => &[1, 2, 4, 5],
        ("heaven7", "2") => &[3, 4],
        ("heaven8", "enter") => &[1, 2],
        ("heaven8", "1") => &[3, 4, 5],
        ("heaven11", "enter") => &[1, 5, 6],
        ("heaven11", "1") => &[2, 3, 4],
        ("double4b", "enter") => &[1, 2],
        ("double6b", "enter") => &[1, 2],
        ("double6b", "1") => &[3, 4],
        ("double6b", "4") => &[5, 9],
        ("trash0" | "trash1" | "trash2" | "trash3" | "trash4" | "trash5", "enter") => &[1, 2],
        ("lokk12" | "lokk13" | "lokk14" | "lokk23" | "lokk24" | "lokk34", "2")
        | ("lokksp", "1" | "2")
        | ("trash0" | "trash1" | "trash2" | "trash3" | "trash4" | "trash5", "1" | "2")
        | ("marketsp", "1")
        | ("market", "2" | "8" | "9" | "10" | "11" | "12" | "13")
        | ("sacrifice1", "1" | "5") => return Some(vec!["choice_leave".into()]),
        _ => return None,
    };
    Some(options.iter().map(|option| format!("choice_ro5_{stem}_{option}")).collect())
}

pub(in crate::rlv2) fn choice_condition(
    current: &Value,
    player: &Value,
    choice: &ChoiceRow,
) -> Option<bool> {
    if choice.id == "choice_ro5_heaven1_2" {
        let required = choice.description.split_once("<@ro5.get>")?.1
            .split_once("</>")?.0.parse::<usize>().ok()?;
        return Some(current["troop"]["chars"].as_object().is_some_and(|chars| {
            chars.values().filter(|ch| jiyuan_mechanics::candled(ch)).count() >= required
        }));
    }
    if !choice.id.starts_with("choice_ro5_lokk") || !choice.description.starts_with("当前") {
        return None;
    }
    let (condition, number) = choice.description.split_once("<@ro5.get>")?;
    let threshold = number.split_once("</>")?.0.parse::<i64>().ok()?;
    let resource = if condition.contains("源石锭") {
        player["property"]["gold"].as_i64().unwrap_or_default()
    } else if condition.contains("希望") {
        scene::available_hope(player)
    } else if condition.contains("票券") {
        current["inventory"]["consumable"]["rogue_5_divinationkit"].as_i64().unwrap_or_default()
    } else if condition.contains("烛火") {
        return player["cursor"]["zone"].as_i64().filter(|zone| is_zone(current, *zone))
            .map(|zone| ap(current, zone) <= threshold);
    } else if condition.contains("生命值上限") {
        player["property"]["hp"]["max"].as_i64().unwrap_or_default()
    } else if condition.contains("生命值") {
        player["property"]["hp"]["current"].as_i64().unwrap_or_default()
    } else {
        return None;
    };
    if condition.contains("大于等于") {
        Some(resource >= threshold)
    } else if condition.contains("小于等于") {
        Some(resource <= threshold)
    } else {
        Some(resource == threshold)
    }
}

pub(in crate::rlv2) fn trade_available(state: &mut PlayerState, choice: &str) -> bool {
    let Some(suffix) = choice.strip_prefix("choice_ro5_marketsp_") else {
        return true;
    };
    if suffix == "20" {
        return crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", "2"]).is_some();
    }
    crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", suffix]).is_none()
}

pub(in crate::rlv2) fn record_trade(
    state: &mut PlayerState,
    choice: &str,
    description: &str,
) -> Result<(), RuleError> {
    if let Some(suffix) = choice.strip_prefix("choice_ro5_marketsp_").filter(|_| description.starts_with("仅一次")) {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "sky", "marketTrades", suffix], 1)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn ending_gate(state: &mut PlayerState, zone: i64, index: &str) -> bool {
    zone_meta(state, zone).as_ref()
        .and_then(|meta| meta["endingGate"].as_str()) == Some(index)
}

fn reveal_nodes(
    zone: &mut Value,
    kind: Option<i64>,
    count: usize,
    rng: &mut SeededRng,
) {
    let Some(nodes) = zone["nodes"].as_object_mut() else {
        return;
    };
    let mut hidden: Vec<_> = nodes.iter_mut()
        .filter(|(_, node)| node["state"].as_i64() == Some(0)
            && kind.is_none_or(|kind| node["type"].as_i64() == Some(kind)))
        .map(|(_, node)| node)
        .collect();
    shuffled(&mut hidden, rng);
    for node in hidden.into_iter().take(count) {
        node["state"] = json!(SKY_UNLOCK);
    }
}

fn reveal_feature(pkg: &Package, item: &str, zone: &mut Value, rng: &mut SeededRng) -> bool {
    let mut applied = false;
    for effect in relic_buffs(pkg, "rogue_5", item).into_iter().flatten() {
        if effect.key != "spzone_node_rand_unlock"
            || effect.text("zone").is_some_and(|id| zone["id"] != id)
        {
            continue;
        }
        let kind = effect.text("node_sky").and_then(|name| {
            KINDS.into_iter().find(|kind| kind.name == name).map(|kind| kind.value)
        });
        let count = effect.num("count").unwrap_or(1.).clamp(0., 99.) as usize;
        reveal_nodes(zone, kind, count, rng);
        applied = true;
    }
    applied
}

pub(in crate::rlv2) fn reveal_current_shops(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, now: i64,
) -> Result<(), RuleError> {
    let Some(key) = player["cursor"]["zone"].as_i64() else { return Ok(()) };
    let Some(zone) = current.pointer_mut(&zone_path(key)) else { return Ok(()) };
    let id = jiyuan_mechanics::SHUTTLE;
    let mut rng = SeededRng::new(seed(now, "rogue_5", id));
    let before = revealed(zone);
    for buff in relic_buffs(pkg, "rogue_5", id).into_iter().flatten() {
        if buff.key == "immediate_reward" && buff.text("zone_type").as_deref() == Some("SPZONE")
            && buff.text("id").is_some_and(|item| reveal_feature(pkg, &item, zone, &mut rng))
        {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "sky", "entryRewards", id], 1)?;
            run_counter_add(state, &["skyUnlockedNodes"], revealed(zone) - before);
            break;
        }
    }
    Ok(())
}

fn apply_entry_buffs(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    return_zone: i64,
    ap_item: &str,
    zone: &mut Value,
    rng: &mut SeededRng,
) -> Result<i64, RuleError> {
    let relics: BTreeSet<_> = current.pointer("/inventory/relic").and_then(Value::as_object)
        .into_iter().flat_map(|all| all.values())
        .filter_map(|relic| relic["id"].as_str()).collect();
    let mut ap = 0_i64;
    let source_zone = format!("zone_{return_zone}");
    for id in relics {
        let used = ["rlv2", "run", "sky", "entryRewards", id];
        let already_used = crate::ext::ext_get(state, &used).is_some();
        let mut consumed = false;
        for buff in relic_buffs(pkg, "rogue_5", id).into_iter().flatten() {
            if buff.text("zone_from").is_some_and(|id| id != source_zone) {
                continue;
            }
            let count = buff.num("count").unwrap_or(1.) as i64;
            match (buff.key.as_str(), buff.text("id")) {
                ("secret_into_reward", Some(item)) if item == ap_item => {
                    ap = ap.saturating_add(count);
                }
                ("secret_into_reward_once", Some(item)) if !already_used => {
                    if item == ap_item {
                        ap = ap.saturating_add(count);
                        consumed = true;
                    } else {
                        consumed |= reveal_feature(pkg, &item, zone, rng);
                    }
                }
                _ => {}
            }
        }
        if consumed {
            crate::ext::ext_set_i64(state, &used, 1)?;
        }
    }
    Ok(ap)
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
    let (zone_id, layout) = if choice == jiyuan_mechanics::WHISTLE {
        let destination = relic_buffs(pkg, "rogue_5", choice).into_iter().flatten()
            .find(|buff| buff.key == "portal_teleport")
            .and_then(|buff| buff.text("zone_id"));
        match destination.as_deref() {
            Some("zone_sky_1") => ("zone_sky_1", Layout::Feishi),
            _ => return Err(RuleError::internal("镇陵哨的岁兽残识入口配置无效")),
        }
    } else {
        choice_zone(choice).ok_or_else(|| RuleError::bad_request("该选项不是岁兽残识入口"))?
    };
    let return_cursor = player.get("cursor").cloned()
        .ok_or_else(|| RuleError::bad_request("当前来源位置无效"))?;
    let return_zone = return_cursor["zone"].as_i64()
        .ok_or_else(|| RuleError::bad_request("当前来源区域无效"))?;
    if is_zone(current, return_zone) {
        return Err(RuleError::bad_request("当前已在岁兽残识"));
    }
    let sky = current.pointer("/module/sky")
        .ok_or_else(|| RuleError::bad_request("当前对局没有岁兽残识模块"))?;
    let zone_key = next_zone_key(current, sky, zone_id)?;
    let key = zone_key.to_string();
    let module = pkg
        .record(RLV2_TABLE, RLV2_MODULES, "rogue_5")
        .and_then(|record| record.table("Sky"))
        .ok_or_else(|| RuleError::internal("岁兽残识模块数据缺失"))?;
    let constants = module.table("ModuleConsts");
    let ap_item = constants.and_then(|record| record.str("SkyApItemId")).unwrap_or(AP_ITEM);
    let mut rng = SeededRng::new(seed(now, "rogue_5", &format!("sky|{choice}|{zone_id}|{zone_key}")));
    let meta_path = ["rlv2", "run", "sky", "maps", &key];
    let (mut sky_zone, meta) = match (
        current.pointer(&zone_path(zone_key)).cloned(),
        zone_meta(state, zone_key),
    ) {
        (Some(zone), Some(meta)) => (zone, meta),
        _ => {
            let columns = constants.and_then(|record| record.i64("SkyMaxColumns")).unwrap_or(7);
            let subtypes = sky_subtypes(pkg, &module);
            let challenge = current["game"]["predefined"].as_str().unwrap_or_default();
            let (zone, map, meta) = make_zones(zone_id, zone_key, layout, columns, challenge, detail, &subtypes, &mut rng)?;
            current["map"]["zones"][&key] = map;
            crate::ext::ext_set(state, &meta_path, meta.clone())?;
            (zone, meta)
        }
    };
    let origin = meta["origin"].as_i64().ok_or_else(|| RuleError::internal("岁兽残识起点缺失"))?;
    let revealed_before = current.pointer(&zone_path(zone_key)).map_or(0, revealed);
    let (bonus, reveal) = super::super::training_effects::sky_bonus(state, current);
    let ap = stored_ap(current, ap_item)
        .saturating_add(bonus)
        .saturating_add(apply_entry_buffs(state, pkg, current, return_zone, ap_item, &mut sky_zone, &mut rng)?);
    let path = ["rlv2", "run", "sky", "copperReveal"];
    if let Some(count) = crate::ext::ext_get(state, &path).and_then(|value| value.as_u64()) {
        reveal_nodes(&mut sky_zone, None, count as usize, &mut rng);
        crate::ext::ext_remove(state, &path)?;
    }
    if reveal {
        reveal_nodes(&mut sky_zone, None, 1, &mut rng);
    }
    if bonus > 0 {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "trainingSkyBonus"], 1)?;
    }
    run_counter_add(state, &["skyUnlockedNodes"], revealed(&sky_zone) - revealed_before);
    sky_zone["ap"] = json!(ap);
    current["module"]["sky"]["zones"][&key] = sky_zone;
    crate::ext::ext_set(state, ENTRY, return_cursor)?;
    player["cursor"] = json!({"zone":zone_key,"position":{"x":origin / 100,"y":origin % 100}});
    Ok(())
}

fn ap(current: &Value, zone: i64) -> i64 {
    current.pointer(&format!("{}/ap", zone_path(zone))).and_then(Value::as_i64).unwrap_or_default()
}

pub(in crate::rlv2) fn change_ap(current: &mut Value, player: &Value, amount: i64) -> Result<bool, RuleError> {
    let Some(zone) = player.pointer("/cursor/zone").and_then(Value::as_i64)
        .filter(|zone| is_zone(current, *zone))
    else {
        return Ok(false);
    };
    let amount = ap(current, zone).saturating_add(amount);
    if amount < 0 {
        return Err(RuleError::bad_request("岁兽残识烛火不足"));
    }
    current["module"]["sky"]["zones"][zone.to_string()]["ap"] = json!(amount);
    Ok(true)
}

pub(in crate::rlv2) fn visit(
    state: &mut PlayerState,
    current: &mut Value,
    zone: i64,
    index: &str,
    can_retry: bool,
) -> Result<(), RuleError> {
    if !is_zone(current, zone) {
        return Ok(());
    }
    let path = format!("{}/nodes/{index}", zone_path(zone));
    let node = current.pointer(&path)
        .ok_or_else(|| RuleError::bad_request("岁兽残识节点不存在"))?;
    let kind = node["type"].as_i64().unwrap_or_default();
    if node["state"].as_i64() != Some(SKY_UNLOCK) || kind == ORIGIN.value {
        return Err(RuleError::bad_request("岁兽残识节点当前不可进入"));
    }
    let player = current["player"].clone();
    let position = &player["cursor"]["position"];
    let same = matches!((position["x"].as_i64(), position["y"].as_i64()), (Some(x), Some(y)) if node_key(x, y) == index);
    if same && !(can_retry || is_repeatable(kind)) {
        return Err(RuleError::bad_request("已经在该节点"));
    }
    if ap(current, zone) <= 0 {
        return Err(RuleError::bad_request("岁兽残识烛火不足"));
    }
    if kind == TRIAL_GATE.value {
        crate::ext::ext_set(state, &["rlv2", "run", "sky", "trialFrom"], position.clone())?;
    } else if !(can_retry && same) {
        change_ap(current, &player, -1)?;
        super::super::training::spent(state, current, "spZoneSteps", 1)?;
    }
    if let Some(kind) = KINDS.into_iter().find(|entry| entry.value == kind) {
        run_counter_add(state, &["visitedSkyNodeTypes", kind.name], 1);
    }
    Ok(())
}

pub(in crate::rlv2) fn leave_trial(
    state: &mut PlayerState,
    player: &mut Value,
) -> Result<bool, RuleError> {
    let path = ["rlv2", "run", "sky", "trialFrom"];
    let Some(position) = crate::ext::ext_get(state, &path) else {
        return Ok(false);
    };
    player["cursor"]["position"] = position;
    if let Some(trace) = player["trace"].as_array_mut() {
        trace.pop();
    }
    crate::ext::ext_remove(state, &path)?;
    Ok(true)
}

// Mark the node complete before looking at the mission: the final candle can
// be restored here, before the exhaustion check sends the player back.
pub(in crate::rlv2) fn finish(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    index: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let path = zone_path(zone);
    let Some(node) = current.pointer_mut(&format!("{path}/nodes/{index}")) else {
        return Ok(Vec::new());
    };
    let kind = node["type"].as_i64().unwrap_or_default();
    let newly_completed = node["state"].as_i64() == Some(SKY_UNLOCK) && !is_repeatable(kind);
    if newly_completed {
        node["state"] = json!(SKY_CLOSE);
    }
    if kind == TRIAL_GATE.value
        && crate::ext::ext_remove(state, &["rlv2", "run", "sky", "trialFrom"])?
    {
        change_ap(current, player, -1)?;
        super::super::training::spent(state, current, "spZoneSteps", 1)?;
    }
    let index = index.parse::<i64>().map_err(|_| RuleError::internal("岁兽残识节点索引无效"))?;
    let (x, y) = (index / 100, index % 100);
    let mut unlocked = 0;
    for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
        if let Some(node) = current.pointer_mut(&format!("{path}/nodes/{}", node_key(x, y))) {
            if node["state"].as_i64() == Some(0) {
                node["state"] = json!(SKY_UNLOCK);
                unlocked += 1;
            }
        }
    }
    run_counter_add(state, &["skyUnlockedNodes"], unlocked);
    if !newly_completed {
        return Ok(Vec::new());
    }
    let Some(kind) = KINDS.into_iter().find(|entry| entry.value == kind) else {
        return Ok(Vec::new());
    };
    node_completion_rewards(state, pkg, detail, current, player, &path, kind, now)
}

#[allow(clippy::too_many_arguments)]
fn node_completion_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone_path: &str,
    completed: NodeKind,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let held: BTreeSet<_> = current.pointer("/inventory/relic").and_then(Value::as_object)
        .into_iter().flat_map(|slots| slots.values())
        .filter_map(|item| item["id"].as_str().map(str::to_owned)).collect();
    let mut pushes = Vec::new();
    for id in held {
        let used = ["rlv2", "run", "sky", "nodeFinishRewards", &id];
        if crate::ext::ext_get(state, &used).is_some() {
            continue;
        }
        for buff in relic_buffs(pkg, "rogue_5", &id).into_iter().flatten() {
            if buff.key != "node_finish_all_reward" {
                continue;
            }
            let (Some(resource), Some(types), Some(count)) =
                (buff.text("id"), buff.text("node_sky"), buff.num("count")) else { continue };
            if !count.is_finite() || count.fract() != 0.0 || !(1.0..=f64::from(i32::MAX)).contains(&count) {
                continue;
            }
            // Named relic pools do not identify concrete items in this package.
            if !matches!(roguelike_item_type(pkg, detail, &resource).as_deref(),
                Some("SPECIAL_ZONE_AP" | "DIVINATION_KIT"))
            {
                continue;
            }
            let names = types.split(',').map(str::trim).collect::<BTreeSet<_>>();
            let all_complete = names.contains(completed.name)
                && current.pointer(&format!("{zone_path}/nodes")).and_then(Value::as_object)
                    .is_some_and(|nodes| {
                        // 普通与首领变体属于同一可见类别「传说」；不把完全没有
                        // 拾遗或传说节点的特殊布局当作完成了那个类别。
                        let family = |name: &str| match name {
                            "INCIDENT" | "INCIDENT_BOSS" => INCIDENT.value,
                            name => KINDS.iter().find(|entry| entry.name == name)
                                .map_or(0, |entry| entry.value),
                        };
                        let mut remaining: BTreeSet<_> = names.iter().map(|name| family(name)).collect();
                        for node in nodes.values() {
                            let Some(kind) = KINDS.iter().find(|entry|
                                node["type"].as_i64() == Some(entry.value) && names.contains(entry.name)
                            ) else { continue };
                            if node["state"].as_i64() != Some(SKY_CLOSE) {
                                return false;
                            }
                            remaining.remove(&family(kind.name));
                        }
                        remaining.is_empty()
                    });
            if !all_complete {
                continue;
            }
            pushes.extend(super::super::battle_reward::grant_reward_item(
                state, pkg, "rogue_5", detail, player, current,
                &json!({"id":resource,"count":count as i64}), now,
            )?);
            crate::ext::ext_set_i64(state, &used, 1)?;
            pushes.push(super::super::push::message("rlv2FinishRelicMission", json!({"relicId":id})));
            break;
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn leave_if_exhausted(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    if ap(current, zone) > 0 {
        return Ok(false);
    }
    leave(state, current, player, zone)
}

pub(in crate::rlv2) fn leave(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    if !is_zone(current, zone) {
        return Ok(false);
    }
    let cursor = crate::ext::ext_get(state, ENTRY)
        .ok_or_else(|| RuleError::internal("岁兽残识返回位置缺失"))?;
    current["module"]["sky"]["zones"][zone.to_string()]["ap"] = json!(0);
    player["cursor"] = cursor;
    crate::ext::ext_remove(state, ENTRY)?;
    Ok(true)
}

pub(in crate::rlv2) fn battle_rewards(
    detail: &Record<'_>,
    current: &Value,
    now: i64,
    battle_id: &str,
) -> Vec<Value> {
    let held: BTreeSet<_> = current.pointer("/inventory/relic").and_then(Value::as_object)
        .into_iter().flat_map(|items| items.values()).filter_map(|item| item["id"].as_str())
        .collect();
    let pool: Vec<_> = item_pool(detail, "rogue_5", "relic").into_iter()
        .filter(|id| !held.contains(id.as_str())).collect();
    let mut rng = SeededRng::new(seed(now, "rogue_5", &format!("sky-battle|{battle_id}")));
    let reward = |index: usize, id: &str, amount: i64| {
        json!({"index":index,"done":0,"items":[{"id":id,"count":amount,"sub":0}]})
    };
    let mut rewards = vec![reward(0, "rogue_5_divinationkit", 2)];
    if !pool.is_empty() {
        let relic = &pool[rng_below(&mut rng, pool.len())];
        rewards.push(reward(1, relic, 1));
    }
    rewards
}
