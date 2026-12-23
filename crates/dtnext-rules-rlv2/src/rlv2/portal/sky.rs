use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use crate::rlv2::*;
use std::collections::{BTreeMap, BTreeSet};

const SKY_UNLOCK: i64 = 1;
const SKY_CLOSE: i64 = 3;
const ENTRY: &[&str] = &["rlv2", "run", "sky", "entry"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Feishi,
    Jinxi,
}

impl Layout {
    fn origin(self) -> (i64, i64) {
        match self {
            Self::Feishi => (4, 3),
            Self::Jinxi => (1, 3),
        }
    }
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

pub(in crate::rlv2) fn entry_supported(choice: &str) -> bool {
    choice_zone(choice).is_some()
}

fn sky_module(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module("rogue_5")?.table("Sky")
}

fn sky_ap_item<'a>(module: &Record<'a>) -> Option<&'a str> {
    module.table("ModuleConsts")?.nonempty_str("SkyApItemId")
}

fn is_repeatable(pkg: &Package, kind: i64) -> bool {
    pkg.enum_name("enum__Torappu_RoguelikeSkyZoneNodeType", kind)
        .and_then(|id| sky_module(pkg)?.dict_record("NodeData", id))
        .filter(|row| row.i64("EvtType") == Some(kind))
        .and_then(|row| row.bool("IsRepeatedly")) == Some(true)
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
    for row in sky_data.records("SubTypeData") {
        let (Some(kind), Some(subtype)) = (row.i64("EvtType"), row.i64("SubTypeId")) else {
            continue;
        };
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeSkyZoneNodeType", kind) {
            out.entry(name.to_owned()).or_default().push(subtype);
        }
    }
    for options in out.values_mut() {
        if options.iter().any(|&subtype| subtype > 0) {
            options.retain(|&subtype| subtype > 0);
        }
    }
    out
}

fn build_sky_node(
    kind: NodeKind,
    state: i64,
    subtype: i64,
) -> Value {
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
) -> RuleResult<BTreeMap<i64, NodeKind>> {
    let (start_x, start_y) = layout.origin();
    let width = match layout {
        Layout::Feishi if challenge != "rogue_5_challenge_04" => columns,
        _ => 5,
    };
    RuleError::internal_if(width < start_x, "岁兽残识列数不符合内容包配置")?;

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

    let mut pending = pending.into_iter();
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
                pending.next().or_internal("岁兽残识布局节点不足")?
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

fn next_zone_key(current: &Value, sky: &Value, zone_id: &str) -> RuleResult<i64> {
    let mut max_key = 8_i64;
    for zones in [sky.get("zones"), current.pointer("/map/zones")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        for (key, zone) in zones {
            let Ok(index) = key.parse::<i64>() else { continue };
            if zone["id"] == zone_id {
                return Ok(index);
            }
            max_key = max_key.max(index);
        }
    }
    max_key.checked_add(1).or_internal("岁兽残识区域索引溢出")
}

fn map_node(index: i64, kind: NodeKind, nodes: &BTreeMap<i64, NodeKind>) -> Value {
    let x = index / 100;
    let y = index % 100;
    let next = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(|(nx, ny)| nodes.contains_key(&(nx * 100 + ny)))
        .map(|(nx, ny)| json!({ "x": nx, "y": ny }))
        .collect::<Vec<_>>();
    let kind = match kind.name {
        "BATTLE" => 1,
        "BATTLE_HARD" => 2,
        "INCIDENT" | "INCIDENT_BOSS" | "INCIDENT_BOSS_ONLY" | "TRIAL_GATE" | "MARKET" => 32,
        "TREASURE" => 64,
        "SHOP" => 8,
        "SACRIFICE" => 1024,
        "ENTERTAINMENT" => 128,
        _ => 0,
    };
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
) -> RuleResult<(Value, Value, Value)> {
    let kinds = layout_kinds(layout, columns, challenge, rng)?;
    let (start_x, start_y) = layout.origin();
    let origin = start_x * 100 + start_y;
    let mut sky_nodes = Map::new();
    let mut map_nodes = Map::new();
    let mut scenes = Map::new();
    let mut stages = |ids: &[&str]| {
        let mut available: Vec<_> = ids
            .iter()
            .map(|id| format!("ro5_sv_{id}"))
            .filter(|id| detail.dict_record("Stages", id).is_some())
            .collect();
        shuffled(&mut available, rng);
        available
    };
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
        let subtype = subtypes.get(kind.name).map_or(0, |options| {
            options[(rng.next_f64() * options.len() as f64) as usize]
        });
        let node = build_sky_node(kind, state, subtype);
        let mut map_node = map_node(index, kind, &kinds);
        if matches!(kind.name, "BATTLE" | "BATTLE_HARD") {
            let stage = match layout {
                Layout::Feishi => special.take().or_else(|| regular.next().cloned()),
                Layout::Jinxi => regular.next().cloned(),
            }
            .or_internal("岁兽残识关卡内容包缺失")?;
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
            if let Some(scene) = scene.filter(|scene| detail.dict_record("ChoiceScenes", scene).is_some()) {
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
    let consumables = some_or!(current.pointer_mut("/inventory/consumable").and_then(Value::as_object_mut), return 0);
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
                && node["state"].i64_or_zero() != 0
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


pub(in crate::rlv2) fn choice_condition(
    current: &Value,
    player: &Value,
    choice: &ChoiceRow,
) -> Option<bool> {
    if choice.id == "choice_ro5_heaven1_2" {
        let required = choice.description.split_once("<@ro5.get>")?.1
            .split_once("</>")?.0.parse::<usize>().ok()?;
        return Some(current["troop"]["chars"].as_object().is_some_and(|chars| {
            chars.values().filter(|ch| rogue_5_mechanics::candled(ch)).count() >= required
        }));
    }
    if !choice.id.starts_with("choice_ro5_lokk") || !choice.description.starts_with("当前") {
        return None;
    }
    let (condition, number) = choice.description.split_once("<@ro5.get>")?;
    let threshold = number.split_once("</>")?.0.parse::<i64>().ok()?;
    let resource = if condition.contains("源石锭") {
        player["property"]["gold"].i64_or_zero()
    } else if condition.contains("希望") {
        scene::available_hope(player)
    } else if condition.contains("票券") {
        current["inventory"]["consumable"]["rogue_5_divinationkit"].i64_or_zero()
    } else if condition.contains("烛火") {
        return player["cursor"]["zone"].as_i64().filter(|zone| is_zone(current, *zone))
            .map(|zone| ap(current, zone) <= threshold);
    } else if condition.contains("生命值上限") {
        player["property"]["hp"]["max"].i64_or_zero()
    } else if condition.contains("生命值") {
        player["property"]["hp"]["current"].i64_or_zero()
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
    let suffix = some_or!(choice.strip_prefix("choice_ro5_marketsp_"), return true);
    if suffix == "20" {
        return crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", "2"]).is_some();
    }
    crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", suffix]).is_none()
}

pub(in crate::rlv2) fn record_trade(
    state: &mut PlayerState,
    choice: &str,
    description: &str,
) -> RuleResult {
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
    let nodes = some_or!(zone["nodes"].as_object_mut(), return);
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
        let kind = if let Some(name) = effect.label_value("node_sky") {
            let Some(kind) = KINDS.iter().find(|kind| kind.name == name) else { continue };
            Some(kind.value)
        } else { None };
        let count = effect.num("count").unwrap_or(1.).clamp(0., 99.) as usize;
        reveal_nodes(zone, kind, count, rng);
        applied = true;
    }
    applied
}

fn sky_acquire_target(row: &RelicBuff) -> Option<&str> {
    (row.key == "immediate_reward" && row.label_value("zone_type") == Some("SPZONE")
        && row.label_value("trig_type").is_none() && row.num("count").is_some_and(|n| n == 1.0))
        .then(|| row.label_value("id")).flatten()
}

fn receipt<'a>(source: &'a str, row: &'a str) -> [&'a str; 6] {
    ["rlv2", "run", "sky", "entryRewardRows", source, row]
}

/// Current-sky and next-entry are alternate triggers of the same target. Other rows
/// on that instance (e.g. extra AP on the next entry) remain separate entitlements.
pub(in crate::rlv2) fn apply_sky_acquisition(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, id: &str, occurrence: &str,
) -> RuleResult {
    let here = player["cursor"]["zone"].as_i64().filter(|&key| is_zone(current, key));
    let old = crate::ext::ext_get(state, &["rlv2", "run", "sky", "entryRewards", id]).is_some();
    if here.is_none() && !old { return Ok(()); }
    let Some(rows) = relic_buffs(pkg, "rogue_5", id) else { return Ok(()) };
    if !rows.iter().any(|row| sky_acquire_target(row).is_some()) { return Ok(()); }
    if old {
        // An old id-wide paid marker applies to old holdings, not to this actual new instance.
        crate::ext::ext_set_i64(state, &receipt(occurrence, "fresh"), 1)?;
    }
    let Some(key) = here else { return Ok(()) };
    let Some(zone) = current.pointer_mut(&zone_path(key)) else { return Ok(()) };
    let root = crate::rlv2::random::RunRandom::load(state)?;
    let key = key.to_string();
    let before = revealed(zone);
    for (i, row) in rows.iter().enumerate() {
        let Some(item) = sky_acquire_target(row) else { continue };
        let same_target_before = rows[..i].iter().filter(|r| sky_acquire_target(r) == Some(item)).count();
        let paired = rows.iter().enumerate().filter(|(_, r)| r.key == "secret_into_reward_once"
            && r.label_value("zone_type_current") == Some("NORMAL") && r.label_value("id") == Some(item))
            .nth(same_target_before).map(|(j, _)| j);
        let slot = paired.map(|j| format!("entry/{j}")).unwrap_or_else(|| format!("gain/{i}"));
        let path = receipt(occurrence, &slot);
        if crate::ext::ext_get(state, &path).is_some() { continue; }
        let mut rng = SeededRng::new(root.derive(crate::rlv2::random::RngDomain::MapContent,
            &["rogue_5", "sky-acquire", occurrence, &key, &slot]));
        if reveal_feature(pkg, item, zone, &mut rng) {
            crate::ext::ext_set_i64(state, &path, 1)?;
        }
    }
    let added = revealed(zone) - before;
    if added > 0 {
        state.set_value(&["rlv2","current","module","sky","zones",&key], &*zone)?;
        run_counter_add(state, &["skyUnlockedNodes"], added);
    }
    Ok(())
}

fn apply_entry_buffs(
    state: &mut PlayerState, pkg: &Package, current: &Value, return_zone: i64, ap_item: &str,
    zone: &mut Value, rng: &mut SeededRng,
) -> RuleResult<i64> {
    let mut held: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (slot, row) in current["inventory"]["relic"].object_entries() {
        if let Some(id) = row.field_str("id") { held.entry(id).or_default().push(slot.as_str()); }
    }
    let source_zone = format!("zone_{return_zone}");
    let mut ap = 0_i64;
    for (id, mut slots) in held {
        let Some(rows) = relic_buffs(pkg, "rogue_5", id) else { continue };
        let scoped = rows.iter().any(|row| sky_acquire_target(row).is_some());
        if !scoped { slots.truncate(1); }
        let legacy = ["rlv2", "run", "sky", "entryRewards", id];
        let previously_used = crate::ext::ext_get(state, &legacy).is_some();
        for slot in slots {
            let serial = crate::ext::ext_get_i64(state, &["rlv2", "run", "acquisitionSerial", slot, id]);
            let occurrence = format!("{id}/{slot}/{}", serial.unwrap_or(0));
            let legacy_consumed = previously_used && (!scoped || crate::ext::ext_get(state, &receipt(&occurrence, "fresh")).is_none());
            let mut consumed = false;
            for (ordinal, buff) in rows.iter().enumerate() {
                if buff.label_value("zone_from").is_some_and(|id| id != source_zone) { continue; }
                let Some(item) = buff.label_value("id") else { continue };
                let count = buff.num("count").unwrap_or(1.) as i64;
                if buff.key == "secret_into_reward" && item == ap_item { ap = ap.saturating_add(count); }
                if buff.key != "secret_into_reward_once" || legacy_consumed { continue; }
                let key = format!("entry/{ordinal}");
                let path = receipt(&occurrence, &key);
                if scoped && crate::ext::ext_get(state, &path).is_some() { continue; }
                let paid = if item == ap_item { ap = ap.saturating_add(count); true }
                    else { reveal_feature(pkg, item, zone, rng) };
                if paid {
                    if scoped { crate::ext::ext_set_i64(state, &path, 1)?; }
                    else { consumed = true; }
                }
            }
            if consumed { crate::ext::ext_set_i64(state, &legacy, 1)?; }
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
    _now: i64,
) -> RuleResult {
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_5"), "岁兽残识仅适用于岁的界园志异")?;
    RuleError::reject_if(current["game"]["mode"].as_str() == Some("NORMAL"),
        "当前原包未提供天途访问结算层数，无法开启新的常规天途访问；可继续原地图")?;
    let (zone_id, layout) = if choice == rogue_5_mechanics::WHISTLE {
        let destination = relic_buffs(pkg, "rogue_5", choice).into_iter().flatten()
            .find(|buff| buff.key == "portal_teleport")
            .and_then(|buff| buff.text("zone_id"));
        match destination.as_deref() {
            Some("zone_sky_1") => ("zone_sky_1", Layout::Feishi),
            _ => return Err(RuleError::internal("镇陵哨的岁兽残识入口配置无效")),
        }
    } else {
        choice_zone(choice).or_bad_request("该选项不是岁兽残识入口")?
    };
    let return_cursor = player.get("cursor").cloned().or_bad_request("当前来源位置无效")?;
    let return_zone = return_cursor["zone"].as_i64().or_bad_request("当前来源区域无效")?;
    RuleError::reject_if(is_zone(current, return_zone), "当前已在岁兽残识")?;
    let sky = current.pointer("/module/sky").or_bad_request("当前对局没有岁兽残识模块")?;
    let first_visit = sky["zones"].as_object().is_none_or(Map::is_empty)
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "skyEntries"]).unwrap_or(0) == 0;
    let zone_key = next_zone_key(current, sky, zone_id)?;
    let key = zone_key.to_string();
    let module = sky_module(pkg).or_internal("岁兽残识模块数据缺失")?;
    let constants = module.table("ModuleConsts");
    let ap_item = sky_ap_item(&module).or_bad_request("原包缺少岁兽残识行动点物品")?;
    let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::MapTopology, &["rogue_5", "sky", choice, zone_id, &zone_key.to_string()]));
    let meta_path = ["rlv2", "run", "sky", "maps", &key];
    let (mut sky_zone, meta) = match (
        current.pointer(&zone_path(zone_key)).cloned(),
        zone_meta(state, zone_key),
    ) {
        (Some(zone), Some(meta)) if current["map"]["zones"].get(&key).is_some() => (zone, meta),
        (None, None) if current["map"]["zones"].get(&key).is_none() => {
            // zone_sky_3 is a native Zones row but is not a GameConst.PortalZones entry.
            detail.dict_record("Zones", zone_id).or_bad_request("原包没有该岁兽残识区域")?;
            super::super::map::custom_floor_config(state, pkg, "rogue_5", return_zone, "岁兽残识地图")?;
            let columns = constants.and_then(|record| record.i64("SkyMaxColumns")).filter(|n| *n > 0)
                .or_bad_request("原包缺少岁兽残识列数")?;
            let subtypes = sky_subtypes(pkg, &module);
            let challenge = current["game"]["predefined"].str_or_empty();
            let (zone, map, meta) = make_zones(zone_id, zone_key, layout, columns, challenge, detail, &subtypes, &mut rng)?;
            current["map"]["zones"][&key] = map;
            crate::ext::ext_set(state, &meta_path, meta.clone())?;
            (zone, meta)
        }
        _ => return Err(RuleError::bad_request("已有岁兽残识地图、模块或入场记录不完整，未重建")),
    };
    let origin = meta["origin"].as_i64().or_internal("岁兽残识起点缺失")?;
    let revealed_before = current.pointer(&zone_path(zone_key)).map_or(0, revealed);
    let (bonus, reveal) = super::super::training_effects::sky_bonus(state, current);
    let growth = if first_visit {
        use super::super::development::{effects::{self, Effect}, run_nodes};
        effects::amount(pkg, "rogue_5", run_nodes(state, "rogue_5").as_ref(), Effect::FirstSkyAp, None)
    } else { 0 };
    let ap = stored_ap(current, ap_item)
        .saturating_add(bonus).saturating_add(growth)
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
    run_counter_add(state, &["skyEntries"], 1);
    rogue_5_combat::on_enter_sky(pkg, current);
    Ok(())
}

fn ap(current: &Value, zone: i64) -> i64 {
    current.pointer(&format!("{}/ap", zone_path(zone))).and_then(Value::as_i64).unwrap_or_default()
}

pub(in crate::rlv2) fn change_ap(current: &mut Value, player: &Value, amount: i64) -> RuleResult<bool> {
    let zone = some_or!(player["cursor"]["zone"].as_i64().filter(|zone| is_zone(current, *zone)), return Ok(false));
    let amount = ap(current, zone).saturating_add(amount);
    RuleError::reject_if(amount < 0, "岁兽残识烛火不足")?;
    current["module"]["sky"]["zones"][zone.to_string()]["ap"] = json!(amount);
    Ok(true)
}

pub(in crate::rlv2) fn visit(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: i64,
    index: &str,
    can_retry: bool,
) -> RuleResult {
    if !is_zone(current, zone) {
        return Ok(());
    }
    let path = format!("{}/nodes/{index}", zone_path(zone));
    let node = current.pointer(&path).or_bad_request("岁兽残识节点不存在")?;
    let kind = node["type"].i64_or_zero();
    RuleError::reject_if(node["state"].as_i64() != Some(SKY_UNLOCK) || kind == ORIGIN.value, "岁兽残识节点当前不可进入")?;
    let player = current["player"].clone();
    let position = &player["cursor"]["position"];
    let same = matches!((position["x"].as_i64(), position["y"].as_i64()), (Some(x), Some(y)) if node_key(x, y) == index);
    RuleError::reject_if(same && !(can_retry || is_repeatable(pkg, kind)), "已经在该节点")?;
    RuleError::reject_if(ap(current, zone) <= 0, "岁兽残识烛火不足")?;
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

pub(in crate::rlv2) fn leave_trial(state: &mut PlayerState, player: &mut Value) -> RuleResult<bool> {
    let path = ["rlv2", "run", "sky", "trialFrom"];
    let position = some_or!(crate::ext::ext_get(state, &path), return Ok(false));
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
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    index: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let path = zone_path(zone);
    let Some(node) = current.pointer_mut(&format!("{path}/nodes/{index}")) else {
        return Ok(Vec::new());
    };
    let kind = node["type"].i64_or_zero();
    let newly_completed = node["state"].as_i64() == Some(SKY_UNLOCK) && !is_repeatable(pkg, kind);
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
    let kind = some_or!(KINDS.into_iter().find(|entry| entry.value == kind), return Ok(Vec::new()));
    node_completion_rewards(state, pkg, detail, current, player, &path, kind, now)
}

#[allow(clippy::too_many_arguments)]
fn node_completion_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone_path: &str,
    completed: NodeKind,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let held: BTreeSet<_> = current["inventory"]["relic"].as_object()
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
            pushes.extend(RunRewards::new(pkg, "rogue_5", detail, now)
                .give(state, player, current, &resource, count as i64)?);
            crate::ext::ext_set_i64(state, &used, 1)?;
            pushes.push(super::super::push::message("rlv2FinishRelicMission", json!({"relicId":id})));
            break;
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn leave_if_exhausted(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    if ap(current, zone) > 0 {
        return Ok(false);
    }
    leave(state, pkg, current, player, zone)
}

pub(in crate::rlv2) fn leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    if !is_zone(current, zone) {
        return Ok(false);
    }
    let cursor = crate::ext::ext_get(state, ENTRY).or_internal("岁兽残识返回位置缺失")?;
    let remaining = ap(current, zone);
    if remaining > 0 && keeps_candle(pkg, &current["game"]) {
        let item = sky_module(pkg).and_then(|module| sky_ap_item(&module))
            .or_bad_request("原包缺少岁兽残识行动点物品")?;
        consumable_add(current, item, remaining);
    }
    current["module"]["sky"]["zones"][zone.to_string()]["ap"] = json!(0);
    player["cursor"] = cursor;
    crate::ext::ext_remove(state, ENTRY)?;
    Ok(true)
}

fn keeps_candle(pkg: &Package, game: &Value) -> bool {
    if game["theme"] != "rogue_5" || game["mode"] != "CHALLENGE" { return false; }
    game["predefined"].as_str().and_then(|id| {
        pkg.rogue_detail("rogue_5")?.dict_record("Challenges", id)
    }).is_some_and(|challenge| {
        dtnext_data::record::strings(challenge.list("ChallengeConditionDes"))
            .any(|clause| clause == "离开岁兽残识时不再清空烛火")
    })
}

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    _now: i64,
    _battle_id: &str,
) -> RuleResult<Vec<Value>> {
    let visit = crate::rlv2::exploration::cursor_visit_key(&current["player"]).or_internal("岁兽残识战斗缺少节点游标")?;
    let random = crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::Reward, &["rogue_5", "sky-battle", &visit]);
    let reward = |index: usize, id: &str, amount: i64| {
        json!({"index":index,"done":0,"items":[{"id":id,"count":amount,"sub":0}]})
    };
    let mut rewards = vec![reward(0, "rogue_5_divinationkit", 2)];
    if let Some(relic) = rogue_5_mechanics::pick_relics(state, detail, current, false, random, 1)?.first() {
        rewards.push(reward(1, relic, 1));
    }
    Ok(rewards)
}

pub(in crate::rlv2) mod sky_battle {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;
    use base64::prelude::*;
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;
    use std::io::{Cursor, Read, Write};

    const MAX_ZIP_SIZE: usize = 16 * 1024;
    const MAX_JSON_SIZE: usize = 32 * 1024;
    const MAX_ACTIONS: usize = 256;
    const MAX_COUNT: i32 = 4096;

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct SkyBattleSnapshot {
        entry: String,
        actions: Vec<[i32; 5]>,
    }

    #[derive(Serialize, Deserialize)]
    struct ClientSnapshot {
        #[serde(rename = "actionKill")]
        action_kill: Vec<[i32; 5]>,
    }

    #[derive(Serialize, Deserialize)]
    struct NodeBattle {
        stage: String,
        seed: i32,
        snapshot: Option<SkyBattleSnapshot>,
    }

    pub(in crate::rlv2) fn counts(report: &Value) -> Option<[i32; 2]> {
        let extra = &report["battleData"]["stats"]["extraBattleInfo"];
        let keyed = extra.object_entries()
            .map(|(key, count)| (key.as_str(), count));
        let pairs = extra.array_items()
            .filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])));
        let mut killed_by_enemy = BTreeMap::new();
        let mut total = 0;
        for (key, count) in keyed.chain(pairs) {
            let Some(count) = count
                .as_i64()
                .and_then(|count| i32::try_from(count).ok())
                .filter(|count| (0..=MAX_COUNT).contains(count))
            else {
                continue;
            };
            let mut parts = key.split(',');
            match (parts.next(), parts.next(), parts.next(), parts.next()) {
                (Some("SIMPLE"), Some(_), Some("sky_total_count"), None) => total = total.max(count),
                (Some("SIMPLE"), Some(enemy), Some("sky_kill_count"), None) => {
                    let recorded = killed_by_enemy.entry(enemy).or_insert(0);
                    *recorded = (*recorded).max(count);
                }
                _ => {}
            }
        }
        let killed = killed_by_enemy
            .into_values()
            .fold(0_i32, i32::saturating_add);
        (total > 0 && killed <= total).then_some([killed, total])
    }

    pub(in crate::rlv2) fn decode(encoded: &str) -> Option<SkyBattleSnapshot> {
        if encoded.len() > MAX_ZIP_SIZE.div_ceil(3) * 4 {
            return None;
        }
        let bytes = BASE64_STANDARD.decode(encoded).ok()?;
        if bytes.len() > MAX_ZIP_SIZE {
            return None;
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
        if zip.len() != 1 {
            return None;
        }
        let mut file = zip.by_index(0).ok()?;
        let entry = file.name().to_owned();
        if !file.is_file() || entry.is_empty() || entry.len() > 64 || file.size() > MAX_JSON_SIZE as u64
        {
            return None;
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take(MAX_JSON_SIZE as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX_JSON_SIZE {
            return None;
        }
        let parsed: ClientSnapshot = dtnext_json::from_slice(&bytes).ok()?;
        if parsed.action_kill.is_empty() || parsed.action_kill.len() > MAX_ACTIONS {
            return None;
        }
        let mut actions = BTreeMap::new();
        for [sub, wave, fragment, action, count] in parsed.action_kill {
            if !(-1..=MAX_COUNT).contains(&sub)
                || ![wave, fragment, action]
                    .into_iter()
                    .all(|index| (0..=MAX_COUNT).contains(&index))
                || !(1..=MAX_COUNT).contains(&count)
                || actions
                    .insert([sub, wave, fragment, action], count)
                    .is_some()
            {
                return None;
            }
        }
        Some(SkyBattleSnapshot {
            entry,
            actions: rows(actions),
        })
    }

    fn rows(actions: BTreeMap<[i32; 4], i32>) -> Vec<[i32; 5]> {
        actions
            .into_iter()
            .map(|([sub, wave, fragment, action], count)| [sub, wave, fragment, action, count])
            .collect()
    }

    fn encode(snapshot: &SkyBattleSnapshot) -> RuleResult<String> {
        let encode_error = |error: &dyn std::fmt::Display| {
            RuleError::internal(format!("岁兽残识战斗快照编码失败：{error}"))
        };
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(&snapshot.entry, options)
            .map_err(|error| encode_error(&error))?;
        let contents = serde_json::to_vec(&ClientSnapshot {
            action_kill: snapshot.actions.clone(),
        })
        .map_err(|error| encode_error(&error))?;
        zip.write_all(&contents)
            .map_err(|error| encode_error(&error))?;
        let bytes = zip
            .finish()
            .map_err(|error| encode_error(&error))?
            .into_inner();
        Ok(BASE64_STANDARD.encode(bytes))
    }

    fn node_battle(state: &mut PlayerState, path: &[&str], stage: &str) -> RuleResult<Option<NodeBattle>> {
        Ok(crate::ext::ext_read::<NodeBattle>(state, path)?.filter(|battle| battle.stage == stage))
    }

    pub(in crate::rlv2) fn prepare(
        state: &mut PlayerState,
        zone: &str,
        node: &str,
        stage: &str,
        _now: i64,
        battle: &mut Value,
    ) -> RuleResult {
        let path = ["rlv2", "run", "sky", "battles", zone, node];
        let node_battle = match node_battle(state, &path, stage)? {
            Some(battle) => battle,
            None => {
                let roll = crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::Battle, &["rogue_5", "sky-node", zone, node, stage]);
                let battle = NodeBattle {
                    stage: stage.to_owned(),
                    seed: ((roll % i32::MAX as u64) as i32).max(1),
                    snapshot: None,
                };
                crate::ext::ext_set(state, &path, json!(battle))?;
                battle
            }
        };
        battle["seed"] = json!(node_battle.seed);
        battle["battleFailDisplay"] = json!(1);
        if let Some(snapshot) = &node_battle.snapshot {
            battle["battleSnapshot"] = json!(encode(snapshot)?);
        }
        Ok(())
    }

    pub(in crate::rlv2) fn settle(
        state: &mut PlayerState,
        zone: i64,
        node: &str,
        stage: &str,
        attempt: Option<&SkyBattleSnapshot>,
        counts: Option<[i32; 2]>,
        victory: bool,
    ) -> RuleResult {
        let zone = zone.to_string();
        let path = ["rlv2", "run", "sky", "battles", &zone, node];
        let mut previous = some_or!(node_battle(state, &path, stage)?, return Ok(()));
        let progress_path = [
            "rlv2",
            "current",
            "module",
            "sky",
            "zones",
            &zone,
            "nodes",
            node,
            "battleProgress",
        ];
        let progress: Option<[i32; 2]> = match state.get(&progress_path) {
            None => None,
            Some(Value::Array(values)) if values.is_empty() => None,
            Some(value) => Some(serde_json::from_value(value)?),
        };
        let next = match (progress, counts) {
            (Some([remaining, total]), Some([killed, _])) => {
                Some([remaining.saturating_sub(killed).max(0), total])
            }
            (None, Some([killed, total])) => Some([total - killed, total]),
            (progress, None) => progress,
        };
        if let Some([remaining, total]) = next {
            state.set_value(
                &progress_path,
                json!([if victory { 0 } else { remaining }, total]),
            )?;
        }
        if victory {
            crate::ext::ext_remove(state, &path)?;
            return Ok(());
        }
        let attempt = some_or!(attempt, return Ok(()));
        // 客户端只序列化本次尝试的 m_killedEnemies，并在下次开战时读取累计值。
        let mut actions = BTreeMap::new();
        if let Some(snapshot) = previous.snapshot {
            for [sub, wave, fragment, action, count] in snapshot.actions {
                actions.insert([sub, wave, fragment, action], count);
            }
        }
        for &[sub, wave, fragment, action, count] in &attempt.actions {
            let total = actions
                .entry([sub, wave, fragment, action])
                .or_insert(0_i32);
            *total = total.saturating_add(count).min(MAX_COUNT);
        }
        if actions.len() <= MAX_ACTIONS {
            previous.snapshot = Some(SkyBattleSnapshot {
                entry: attempt.entry.clone(),
                actions: rows(actions),
            });
            crate::ext::ext_set(state, &path, json!(previous))?;
        }
        Ok(())
    }
}
