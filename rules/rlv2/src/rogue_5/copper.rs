use crate::rlv2::runtime::pending::PendingQueue;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};
use super::super::*;

mod divine;
mod events;
pub(in crate::rlv2) use events::{agent, relic_exchange};
pub(in crate::rlv2) use divine::{
    battle_stage as divine_battle_stage, begin as begin_divine, choice_available as divine_choice_available,
    followup as divine_followup, next_scene as divine_next_scene, project_options as divine_project_options,
    trial_failure as divine_trial_failure,
};


// 推送只读取完成后的岁时状态，不再次抽样、发放或改变钱盒。
pub(in crate::rlv2) fn transition_pushes(
    pkg: &Package, before: &Value, after: &Value, out: &mut Vec<Value>,
) {
    use super::super::push::message;
    let old_ids = |v: &Value| v.array_items().filter_map(Value::as_str)
        .map(str::to_owned).collect::<BTreeSet<_>>();
    let a = old_ids(&before["module"]["wrath"]["wraths"]);
    let b = old_ids(&after["module"]["wrath"]["wraths"]);
    let wrath = document(pkg, "Wrath");
    let rows = wrath.as_ref().map(|r| records(r, "WrathData")).unwrap_or_default();
    for id in b.difference(&a) {
        let source = rows.get(id.as_str()).filter(|r| r.bool("IsPacified") == Some(true))
            .and_then(|row| {
                let group = row.str("Group")?;
                a.difference(&b).find(|old| rows.get(old.as_str())
                    .is_some_and(|data| data.str("Group") == Some(group)))
            });
        if let Some(cost) = source {
            out.push(message("rlv2PacifyWrath", json!({"cost":cost,"gain":id})));
        } else {
            out.push(message("rlv2GotWrath", json!({"id":id})));
        }
    }
    fn draw(v: &Value) -> Option<&Value> {
        common::pending_slice(&v["player"]).iter()
            .find(|event| event.pointer("/content/drawCopper").is_some())
    }
    let old = draw(before);
    let Some(next) = draw(after).filter(|n| Some(*n) != old) else { return };
    let result = &next["content"]["drawCopper"];
    let extra = result["hitReason"].object_entries()
        .filter(|(_, v)| v.as_i64() == Some(1)).count();
    let exchange = result["exchangeInfo"].as_array().map_or(0, Vec::len);
    for (path, count) in [("rlv2DrawCopperExtra", extra), ("rlv2DrawCopperExchange", exchange)] {
        if count > 0 { out.push(message(path, json!({"count":count}))); }
    }
    let uniform = document(pkg, "Copper")
        .and_then(|root| root.dict_record("CopperDivineData", result["divineEventId"].as_str()?))
        .and_then(|row| row.i64("ResultType"))
        .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", v));
    if matches!(uniform, Some("GOOD" | "BAD")) {
        if let Some(count) = result["copper"].as_array().map(Vec::len).filter(|&count| count > 0) {
            out.push(message("rlv2DrawCopperAllLuckyLevel", json!({"count":count})));
        }
    }
}

const THEME: &str = "rogue_5";
const GOLD: &str = "rogue_5_gold";
const TICKET: &str = "rogue_5_divinationkit";
const BLANK: &str = "rogue_5_copper_B_01_a";
const REDRAWS: &[&str] = &["rlv2", "run", "copperRedraws"];
const DIVINE_GROUP: &str = "rogue_5_nextlevel_1";

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum CopperCommand {
    Redraw { freeze_indexes: Vec<String> },
    ConfirmDraw,
    Change { index: String },
    Gild { choice: Option<String>, leave: bool },
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopperDraw {
    pub copper: Vec<String>,
    pub divine_event_id: String,
    pub hit_reason: BTreeMap<String, i64>,
    pub exchange_info: Vec<Value>,
}

fn records<'a>(record: &Record<'a>, field: &str) -> BTreeMap<&'a str, Record<'a>> {
    dtnext_data::record::key_values(record.list(field)).collect()
}

fn document<'a>(pkg: &'a Package, field: &str) -> Option<Record<'a>> {
    pkg.rogue_module(THEME)?.table(field)
}

fn copper_replacement<'a>(module: &Record<'a>, alias: &str) -> Option<&'a str> {
    module.list("ChangeCopperMap")?.find_by_str("Key", alias)?.nonempty_str("Value")
}

pub(in crate::rlv2) fn collectable_ids<'a>(module: &Record<'a>) -> BTreeSet<&'a str> {
    let aliases: BTreeSet<_> = module.records("ChangeCopperMap")
        .filter_map(|row| row.nonempty_str("Key")).collect();
    dtnext_data::record::key_values(module.list("CopperData"))
        .filter_map(|(id, _)| (!aliases.contains(id)).then_some(id))
        .collect()
}

pub(in crate::rlv2) fn projection() -> Value {
    json!({"bag": {}, "redrawCost": 0, "redrawFreeze": false, "redrawFreezeCnt": 0})
}

fn record_coin(state: &mut PlayerState, coin: &Record<'_>) -> RuleResult {
    let id = coin.nonempty_str("Id").or_internal("通宝缺少图鉴编号")?;
    super::super::settle::note_discovery(state, "copper", id)
}

pub(super) fn archive_group<'a>(detail: &Record<'a>, archive: &Record<'a>, id: &str) -> Option<Record<'a>> {
    // 捕风的四个方向和部分升级通宝共用 GroupId，品相必须沿图鉴里的实体分组查找。
    let base = detail.dict_record("Items", id)?.nonempty_str("ItemIconGroupId")?;
    archive.dict_record("Coppers", base)
        .filter(|row| dtnext_data::record::strings(row.list("CoppersInGroup")).any(|member| member == id))
}

fn gilded_variants<'a>(
    detail: &Record<'a>, coins: &BTreeMap<&str, Record<'_>>, id: &str, fixed: Option<&str>, now: i64,
) -> RuleResult<Vec<&'a str>> {
    let archive = detail.table("ArchiveComp").and_then(|row| row.table("Copper"))
        .or_internal("缺少藏钱木盒图鉴")?;
    let group = archive_group(detail, &archive, id).or_internal("通宝不在藏钱木盒中")?;
    let mut variants = Vec::new();
    for next in dtnext_data::record::strings(group.list("CoppersInGroup")) {
        let coin = coins.get(next).or_internal("藏钱木盒中的通宝缺少配置")?;
        let Some(kind) = coin.nonempty_str("GildTypeId") else { continue };
        if fixed.is_some_and(|wanted| wanted != kind) { continue; }
        let gild = archive.dict_record("Coppers", kind).or_internal("通宝品相缺少图鉴配置")?;
        if common::enrollment_open(detail, gild.str("EnrollId"), now) {
            variants.push(next);
        }
    }
    Ok(variants)
}

fn copper_rules(pkg: &Package) -> Option<&Value> {
    Some(catalog::loaded(pkg).ok()?.table("rogue_5.localDifficultyCopper"))
}

fn initial_bag(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    coins: &BTreeMap<&str, Record<'_>>,
    now: i64,
) -> RuleResult {
    if current["module"]["copper"]["bag"].as_object()
        .is_some_and(|bag| !bag.is_empty())
    {
        return Ok(());
    }
    current["module"]["copper"] = projection();
    let difficulty = difficulty_effects::current(pkg,current);
    let challenge = current["game"]["predefined"].str_or_empty();
    let mut ids = challenge_coins(pkg, challenge, coins, now)?.unwrap_or_else(|| {
        let mut base = vec![BLANK.to_owned()];
        base.extend((6..=10).map(|i| format!("rogue_5_copper_B_{i:02}_a")));
        base
    });
    if difficulty.enabled("copper.extra") && challenge.is_empty() {
        let n = copper_rules(pkg).and_then(|v|v["additionalBlank"].as_u64())
            .or_bad_request("当前内容未提供初始钱盒新增通宝的数量")?;
        ids.extend(std::iter::repeat_n(BLANK.to_owned(),n as usize));
    }
    if difficulty.enabled("copper.replace") {
        let mut replacements = (2..=5).map(|i| format!("rogue_5_copper_B_{i:02}_a"));
        for id in ids.iter_mut().filter(|id| id.as_str() == BLANK) {
            if let Some(next) = replacements.next() {
                *id = next;
            }
        }
    }
    let mut bonus_draws = 0;
    for buff in held_buffs(pkg, current) {
        if buff.key != "immediate_reward" {
            continue;
        }
        let count = buff.num("count").unwrap_or(1.0) as i64;
        match buff.text("id").as_deref() {
            Some(id) if coins.contains_key(id) => ids.extend((0..count).map(|_| id.to_owned())),
            Some("rogue_5_draw_number" | "rogue_5_copper_draw_num") => bonus_draws += count,
            _ => {}
        }
    }
    consumable_add(current, "rogue_5_draw_number", bonus_draws);
    for (index, id) in ids.iter().enumerate() {
        let coin = coins.get(id.as_str())
            .ok_or_else(|| RuleError::internal(format!("初始通宝配置缺失：{id}")))?;
        current["module"]["copper"]["bag"][format!("c_{index}")] =
            coin_instance(pkg, coin, id, now);
        coin_gained(state, pkg, coin, current, now, CoinReceipt::Initial)?;
    }
    Ok(())
}

fn starting_gild<'a>(pkg: &'a Package, challenge: &str) -> RuleResult<&'a str> {
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let row = detail.dict_record("Challenges", challenge).or_internal("缺少当前挑战的初始品相")?;
    let name = dtnext_data::record::strings(row.list("ChallengeConditionDes"))
        .find_map(|text| text.strip_prefix("初始携带的通宝附带品相")
            .and_then(|text| text.strip_suffix("（不包括来自分队的通宝）")))
        .or_internal("无法确定当前挑战初始通宝的品相")?;
    let copper = document(pkg, "Copper").or_internal("缺少通宝数据")?;
    let variants = records(&copper, "CopperGildTypeData");
    let mut matches = variants.into_iter().filter(|(_, row)| row.str("GildName") == Some(name));
    let (id, _) = matches.next().or_internal("缺少当前挑战的品相编号")?;
    RuleError::internal_if(matches.next().is_some(), "当前挑战的品相编号不唯一")?;
    Ok(id)
}

fn challenge_coins(
    pkg: &Package,
    challenge: &str,
    coins: &BTreeMap<&str, Record<'_>>,
    now: i64,
) -> RuleResult<Option<Vec<String>>> {
    let suffixes: &[&str] = match challenge {
        "rogue_5_challenge_01" => &[
            "S_3_a", "B_06_a", "B_06_a", "B_06_a", "B_06_a", "R_04_a", "R_11_a", "S_8_a", "R_08_a",
        ],
        "rogue_5_challenge_02" => &[
            "F_12_a", "F_15_a", "F_16_a", "F_17_a", "F_18_a", "F_19_a", "F_20_a", "F_22_a",
            "F_24_a", "F_27_a",
        ],
        "rogue_5_challenge_03" => &["R_14_f", "S_7_f", "R_06_f", "E_28_f", "R_05_f"],
        "rogue_5_challenge_04" => &[
            "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "B_09_a", "U_8_a", "U_9_a",
        ],
        "rogue_5_challenge_05" | "rogue_5_challenge_06" => &[
            "B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "B_01_a", "B_01_a", "B_01_a",
            "B_01_a",
        ],
        "rogue_5_challenge_07" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "S_1_l"],
        "rogue_5_challenge_08" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "S_4_l"],
        "rogue_5_challenge_09" => &["B_06_a", "B_07_a", "B_08_a", "B_09_a", "B_10_a", "U_6_a"],
        "rogue_5_challenge_10" => &[
            "F_14_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "B_07_a", "R_02_a",
            "R_10_a",
        ],
        _ => return Ok(None),
    };
    let mut ids: Vec<_> = suffixes.iter().map(|id| format!("rogue_5_copper_{id}")).collect();
    if matches!(challenge, "rogue_5_challenge_05" | "rogue_5_challenge_06") {
        let gild = starting_gild(pkg, challenge)?;
        let detail = common::theme_detail(pkg, THEME)?;
        for id in &mut ids {
            let variants = gilded_variants(&detail, coins, id, Some(gild), now)?;
            let [variant] = variants.as_slice() else {
                return Err(RuleError::internal("无法确定挑战初始通宝的指定品相"));
            };
            *id = (*variant).to_owned();
        }
    }
    Ok(Some(ids))
}

pub(in crate::rlv2) fn coin_instance(pkg: &Package, coin: &Record<'_>, id: &str, now: i64) -> Value {
    let buffs = coin_buffs(pkg, coin);
    let count = buffs.iter()
        .filter(|buff| {
            buff.key == "copper_gain_count_down"
                && buff.text("trig_type").as_deref() == Some("GAIN")
        })
        .filter_map(|buff| buff.num("count"))
        .sum::<f64>() as i64;
    let layer = buffs.iter()
        .find(|buff| buff.key == "copper_unlock_layer")
        .and_then(|buff| buff.num("init")).unwrap_or(0.) as i64;
    json!({"id": id, "isDrawn": false, "layer": layer, "countDown": count, "ts": now})
}

fn reroll_coin(pkg: &Package, current: &Value) -> Option<(String, i64)> {
    let module = document(pkg, "Copper")?;
    let coins = records(&module, "CopperData");
    let bag = current.pointer("/module/copper/bag")?.as_object()?;
    let mut normal = None;
    bag.iter().find_map(|(slot, item)| {
        if !drawn(item) || item["countDown"].i64_or_zero() <= 0 {
            return None;
        }
        let coin = coins.get(item["id"].as_str()?)?;
        coin_buffs(pkg, coin).into_iter().find_map(|buff| {
            if buff.key == "copper_gain_count_down" && buff.text("trig_type").as_deref() == Some("TAKE_OUT") {
                normal.get_or_insert((slot.clone(), 0));
            }
            if buff.key != "set_force_reroll_type_copper" {
                return None;
            }
            let kind = match buff.text("node_type").as_deref()? {
                "EXPEDITION" => EV_EXPEDITION,
                "BATTLE_SHOP" => EV_BATTLE_SHOP,
                "PORTAL" => EV_PORTAL,
                _ => return None,
            };
            Some((slot.clone(), kind))
        })
    }).or(normal)
}

fn rerollable(node: &Value, target_type: i64) -> bool {
    let kind = node["type"].i64_or_zero();
    matches!(kind, 1 | 2 | 16 | 32 | 1024 | 2048)
        && kind != target_type
        && node["fts"].i64_or_zero() == 0
        && node["zone_end"].as_bool() != Some(true)
}

fn project_node_refresh(pkg: &Package, current: &mut Value) {
    let zone = current["player"]["cursor"]["zone"].i64_or_zero()
        .to_string();
    if current["map"]["zones"][&zone]["type"].as_str() == Some("SP") {
        return;
    }
    let target = reroll_coin(pkg, current).map(|(_, kind)| kind);
    let Some(nodes) = current
        .pointer_mut(&format!("/map/zones/{zone}/nodes"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for node in nodes.values_mut() {
        node["refresh"] = json!({"usedCount": 0, "count": i64::from(target.is_some_and(|kind| rerollable(node, kind))), "cost": 0});
    }
}

fn link_vertical_neighbors(nodes: &mut Value, node: &str, x: i64, y: i64) {
    let Some(nodes) = nodes.as_object_mut() else { return };
    let mut neighbors = Vec::new();
    for other in nodes.values_mut() {
        let Some(row) = other["pos"]["y"].as_i64() else { continue };
        if other["pos"]["x"] == x && row.abs_diff(y) == 1 && other["zone_end"] != true {
            neighbors.push(row);
            link_vertical_edge(other, x, y);
        }
    }
    if let Some(target) = nodes.get_mut(node) {
        for row in neighbors {
            link_vertical_edge(target, x, row);
        }
    }
}

fn link_vertical_edge(node: &mut Value, x: i64, y: i64) {
    let Some(edges) = node["next"].as_array_mut() else { return };
    if let Some(edge) = edges.iter_mut().find(|edge| edge["x"] == x && edge["y"] == y) {
        edge["key"] = json!(true);
    } else {
        edges.push(json!({"x": x, "y": y, "key": true}));
        edges.sort_by_key(|edge| (edge["x"].as_i64(), edge["y"].as_i64()));
    }
}

pub(in crate::rlv2) fn reroll_node(
    state: &mut PlayerState,
    pkg: &Package,
    node: &str,
) -> RuleResult<bool> {
    let mut candidate = state.fork();
    let mut current = some_or!(candidate.get(&["rlv2", "current"]), return Ok(false));
    let player = &current["player"];
    if player["state"].as_str() != Some("WAIT_MOVE")
        || !player["pending"].as_array().is_some_and(Vec::is_empty)
    {
        return Ok(false);
    }
    let floor = player["cursor"]["zone"].i64_or_zero();
    let zone = floor.to_string();
    let (slot, kind) = some_or!(reroll_coin(pkg, &current), return Ok(false));
    let map = &current["map"]["zones"][&zone];
    if map["type"].as_str() == Some("SP") {
        return Ok(false);
    }
    let nodes = some_or!(map["nodes"].as_object(), return Ok(false));
    let target = some_or!(nodes.get(node).filter(|node| rerollable(node, kind)), return Ok(false));
    let from = &player["cursor"]["position"];
    let x = target["pos"]["x"].i64_or_zero();
    let y = target["pos"]["y"].i64_or_zero();
    let entry = nodes
        .values()
        .filter_map(|node| node["pos"]["x"].as_i64())
        .min()
        .unwrap_or(0);
    if super::super::exploration::check_reachable(
        nodes, from, x, y, entry, super::super::exploration::copper_vertical(pkg, &current),
    ).is_err() {
        return Ok(false);
    }
    let mut rng = SeededRng::new(random::draw(
        &mut candidate, &current, "copper-refresh", &format!("{zone}|{node}|{slot}"),
    )?);
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let (kind, stage) = if kind == 0 {
        use super::super::event_kind::*;
        let groups = map["id"].as_str()
            .and_then(|zone_id| detail.dict_record("RollNodeData", zone_id))
            .and_then(|row| row.list("Groups"));
        let mut kinds: Vec<_> = dtnext_data::record::rows(groups)
            .filter_map(|entry| entry.table("Value")?.i64("NodeType"))
            .collect();
        if kinds.is_empty() {
            kinds.extend([BATTLE_NORMAL, BATTLE_ELITE, INCIDENT, REST, SACRIFICE, EXPEDITION]);
        }
        let mut choices = Vec::new();
        for kind in kinds {
            if target["type"].as_i64() == Some(kind) { continue }
            let stage = match kind {
                BATTLE_NORMAL | BATTLE_ELITE => {
                    let difficulty = if kind == BATTLE_NORMAL { "n" } else { "e" };
                    let pool = super::super::map::rogue_5_battle_pool(&detail, floor, difficulty);
                    if pool.is_empty() { continue }
                    Some(pool[rng_below(&mut rng, pool.len())].clone())
                }
                INCIDENT | REST | SACRIFICE | EXPEDITION => None,
                _ => continue,
            };
            choices.push((kind, stage));
        }
        if choices.is_empty() { return Ok(false) }
        choices.swap_remove(rng_below(&mut rng, choices.len()))
    } else {
        (kind, None)
    };
    let stage = if kind == EV_BATTLE_SHOP {
        super::super::map::shop_stage(&crate::rlv2::catalog::loaded(pkg)?.columns, &detail, THEME, floor)
    } else {
        stage
    };
    let target = &mut current["map"]["zones"][&zone]["nodes"][node];
    target["type"] = json!(kind);
    if let Some(stage) = stage {
        target["stage"] = json!(stage);
    } else if target.as_object_mut().and_then(|obj| obj.remove("stage")).is_some() {
        candidate.remove_value_with_delta(&["rlv2", "current", "map", "zones", &zone, "nodes", node, "stage"])?;
    }
    if matches!(kind, EV_BATTLE_SHOP | EV_PORTAL) {
        let options = rogue_5_mechanics::floor_options(&mut candidate, pkg);
        if (kind == EV_BATTLE_SHOP && options.merchant_paths)
            || (kind == EV_PORTAL && x > 0 && options.winding_paths)
        {
            link_vertical_neighbors(&mut current["map"]["zones"][&zone]["nodes"], node, x, y);
        }
    }
    let coin = &mut current["module"]["copper"]["bag"][slot];
    coin["countDown"] = json!(coin["countDown"].as_i64().unwrap_or(1).saturating_sub(1));
    project_node_refresh(pkg, &mut current);
    candidate.save_part("map", current["map"].take())?;
    candidate.save_part("module", current["module"].take())?;
    *state = candidate;
    Ok(true)
}

fn drawn(coin: &Value) -> bool {
    coin["isDrawn"].as_bool() == Some(true) || coin["isDrawn"].as_i64() == Some(1)
}

fn has_lucky_level(pkg: &Package, coin: &Record<'_>, level: &str) -> bool {
    coin.bool("IsAllLuckyLevel") == Some(true)
        || coin.i64("LuckyLevel").and_then(|value| {
            pkg.enum_name("enum__Torappu_RoguelikeCopperLuckyLevel", value)
        }) == Some(level)
}

fn held_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    content::inventory_buffs(pkg, current, THEME, true).collect()
}

fn coin_buffs(pkg: &Package, coin: &Record<'_>) -> Vec<RelicBuff> {
    vec_strings(coin, "BuffItemIdList")
        .iter()
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
        .collect()
}

fn redraw_cost(pkg: &Package,current: &Value, used: i64) -> Option<i64> {
    if used == 0 { return Some(0); }
    let difficulty = difficulty_effects::current(pkg,current);
    let stage = usize::try_from(difficulty.count("copper.redrawSurcharge")).ok()?;
    let costs = copper_rules(pkg)?["redraw"].get(stage)?.as_array()?;
    let index = usize::try_from(used.checked_sub(1)?).ok()?.min(costs.len().checked_sub(1)?);
    costs.get(index)?.as_i64().filter(|cost|*cost>=0)
}

fn draw_count(module: &Record<'_>, current: &Value) -> RuleResult<usize> {
    let consts = module.table("ModuleConsts").or_internal("通宝常量缺失")?;
    let inventory = &current["inventory"]["consumable"];
    let count = 3
        + inventory["rogue_5_draw_number"].i64_or_zero()
        + inventory["rogue_5_copper_draw_num"].i64_or_zero();
    Ok(count
        .max(consts.require_i64("CopperDrawMinNum")?)
        .min(consts.require_i64("CopperDrawMaxNum")?)
        .max(0) as usize)
}

fn drawable(detail: &Record<'_>, item: &Value) -> bool {
    let Some(id) = item["id"].as_str() else { return false };
    // The exclusion belongs to the native coin copy, including exchange
    // aliases and gilded editions, not to a spelling of the original ID.
    !detail.dict_record("Items", id).and_then(|row| row.nonempty_str("Usage"))
        .is_some_and(|usage| usage.contains("不会被投出"))
}

fn advance_layer(item: &mut Value, buff: &RelicBuff) {
    let old = item["layer"].i64_or_zero();
    let delta = buff.num("delta").unwrap_or(1.) as i64;
    let min = buff.num("min").unwrap_or_default() as i64;
    let max = buff.num("max").unwrap_or_default() as i64;
    item["layer"] = json!(old.saturating_add(delta).max(min).min(max));
}

pub(in crate::rlv2) fn finish_node(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value, battle: bool,
) {
    super::combat::finish_band_node(state, pkg, current, player, battle);
    let Some(module) = document(pkg, "Copper") else { return };
    let coins = records(&module, "CopperData");
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let key = if current["map"]["zones"][zone]["type"] == "SP" { "node_sky" } else { "node" };
    let Some(bag) = current["module"]["copper"]["bag"].as_object_mut() else { return };
    for item in bag.values_mut() {
        let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
        for buff in coin_buffs(pkg, coin) {
            if buff.text(key).as_deref() != Some(if battle { "BAT" } else { "NOBAT" }) {
                continue;
            }
            match buff.key.as_str() {
                "copper_unlock_layer" if buff.text("trig_layer").as_deref() == Some("NODE_FINISH") => {
                    advance_layer(item, &buff);
                }
                "node_finish_cost" if drawn(item) && buff.text("id").as_deref() == Some("rogue_5_hpmax") => {
                    let hp = &mut player["property"]["hp"]["max"];
                    *hp = json!((hp.as_i64().unwrap_or(1) - buff.num("count").unwrap_or(1.) as i64).max(1));
                    clamp_hp_current(player);
                }
                _ => {}
            }
        }
    }
}

fn exchange_coins(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &mut Map<String, Value>,
    pools: BTreeMap<String, String>,
    rng: &mut SeededRng,
    result: &mut CopperDraw,
) -> RuleResult {
    if pools.is_empty() { return Ok(()) }
    // 本次换出的通宝不占用唯一组，留钱和已选中的新通宝仍占用。
    let mut occupied = bag.iter()
        .filter(|(index, _)| !pools.contains_key(*index))
        .filter_map(|(_, item)| exclusive_group(coins.get(item["id"].as_str()?)?))
        .collect::<BTreeSet<_>>();
    for (index, pool) in pools {
        let item = &mut bag[&index];
        let old = item["id"].as_str().or_internal("钱盒缺少通宝编号")?;
        let next = coins.get_key_value(pool.as_str()).map(|(&id, _)| id)
            .or_else(|| random_coin(pkg, coins, &pool, &mut occupied, rng))
            .or_internal("通宝变化缺少可用候选")?;
        result.exchange_info.push(json!({"cost": old, "gain": next}));
        *item = coin_instance(pkg, &coins[next], next, item["ts"].i64_or_zero());
    }
    Ok(())
}

fn draw(
    pkg: &Package,
    module: &Record<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    frozen: &BTreeSet<&str>,
    sky: bool,
    random_seed: u64,
) -> RuleResult<CopperDraw> {
    let count = draw_count(module, current)?;
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let extra_prob = held_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "copper_pop_out_prob_base")
        .filter_map(|buff| buff.num("prob")).sum::<f64>();
    let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("通宝钱盒缺失")?;
    let mut rng = SeededRng::new(random_seed);
    let mut result = CopperDraw::default();
    // 留钱既未回盒也没有重新投出。先读取整批触发条件，再替换实例，避免依赖槽位遍历顺序。
    let returning_pool = bag.iter()
        .filter(|(index, item)| drawn(item) && !frozen.contains(index.as_str()))
        .filter_map(|(_, item)| coins.get(item["id"].as_str()?))
        .flat_map(|coin| coin_buffs(pkg, coin))
        .find(|buff| buff.key == "copper_exchange_cond"
            && buff.text("trig_type").as_deref() == Some("PUT_BACK")
            && buff.num("is_drawn") == Some(1.0))
        .and_then(|buff| buff.text("id"));
    let mut exchanges = BTreeMap::new();
    for (index, item) in bag.iter_mut() {
        let freeze = frozen.contains(index.as_str());
        if freeze {
            result.hit_reason.insert(index.clone(), 2);
            result.copper.push(index.clone());
        } else if drawn(item) {
            let coin = item["id"].as_str().and_then(|id| coins.get(id)).or_internal("钱盒记录了未知通宝")?;
            let buffs = coin_buffs(pkg, coin);
            if buffs.iter().any(|buff| buff.key == "copper_clear_count_down") {
                item["countDown"] = json!(0);
            }
            let exchange = returning_pool.clone().or_else(|| {
                buffs.iter()
                    .find(|buff| buff.key == "copper_exchange"
                        && buff.text("trig_type").as_deref() == Some("PUT_BACK"))
                    .and_then(|buff| buff.text("id"))
            });
            if let Some(pool) = exchange {
                exchanges.insert(index.clone(), pool);
            }
        }
        item["isDrawn"] = json!(freeze);
    }
    exchange_coins(pkg, coins, bag, exchanges, &mut rng, &mut result)?;
    let slots = bag
        .iter()
        .filter(|(index, item)| !frozen.contains(index.as_str()) && drawable(&detail, item))
        .map(|(index, _)| index.clone())
        .collect::<Vec<_>>();
    let draw_count = count.saturating_sub(frozen.len());
    for index in pick_n(rng.next_f64().to_bits(), &slots, draw_count) {
        result.hit_reason.insert(index.clone(), 0);
        result.copper.push(index);
    }
    for index in slots {
        if result.hit_reason.contains_key(&index) {
            continue;
        }
        let id = bag[&index]["id"].str_or_empty();
        let extra = coins
            .get(id)
            .into_iter()
            .flat_map(|coin| coin_buffs(pkg, coin))
            .filter(|buff| buff.key == "copper_pop_out_prob")
            .any(|buff| rng_chance(&mut rng, buff.num("prob").unwrap_or(0.0)));
        if extra || (extra_prob > 0. && rng_chance(&mut rng, extra_prob)) {
            result.hit_reason.insert(index.clone(), 1);
            result.copper.push(index);
        }
    }
    let mut undrawn_pool = None;
    for index in &result.copper {
        let item = &mut bag[index];
        if !drawn(item) {
            item["isDrawn"] = json!(true);
            let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
            for buff in coin_buffs(pkg, coin) {
                if buff.text("trig_type").as_deref() != Some("TAKE_OUT") {
                    continue;
                }
                match buff.key.as_str() {
                    "copper_exchange_cond" if buff.num("is_drawn") == Some(0.0) => {
                        undrawn_pool = buff.text("id");
                    }
                    "copper_unlock_layer" if buff.text("trig_layer").is_none_or(|s| s == "TAKE_OUT") => {
                        advance_layer(item, &buff);
                    }
                    "copper_gain_count_down" if !sky => {
                        item["countDown"] = json!(buff.num("count").unwrap_or(1.) as i64);
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(pool) = undrawn_pool {
        let exchanges = bag.iter().filter(|(_, item)| !drawn(item))
            .map(|(index, _)| (index.clone(), pool.clone())).collect();
        exchange_coins(pkg, coins, bag, exchanges, &mut rng, &mut result)?;
    }
    let all_lucky = |lucky| {
        result.copper.len() >= 3
            && result.copper.iter().all(|index| {
                bag[index]["id"].as_str().and_then(|id| coins.get(id))
                    .is_some_and(|coin| has_lucky_level(pkg, coin, lucky))
            })
    };
    let result_kind = if all_lucky("HIGH") {
        "GOOD"
    } else if all_lucky("LOW") {
        "BAD"
    } else {
        "NORMAL"
    };
    result.divine_event_id = records(module, "CopperDivineData")
        .into_iter()
        .find(|(_, row)| {
            row.str("GroupId") == Some(DIVINE_GROUP)
                && row
                    .i64("ResultType")
                    .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", v))
                    == Some(result_kind)
        })
        .map(|(id, _)| id.to_owned())
        .unwrap_or_default();
    Ok(result)
}

fn random_coin<'a>(
    pkg: &Package,
    records: &BTreeMap<&'a str, Record<'a>>,
    pool: &str,
    occupied: &mut BTreeSet<&'a str>,
    rng: &mut SeededRng,
) -> Option<&'a str> {
    let lucky = match pool {
        "pool_reroll_copper_high" => Some("HIGH"),
        "pool_reroll_copper_low" => Some("LOW"),
        "pool_reroll_copper" => None,
        _ => return None,
    };
    let candidates = records
        .iter()
        .filter(|(id, coin)| {
            ordinary_coin(id)
                && (!id.starts_with("rogue_5_copper_P_") || lucky == Some("LOW"))
                && exclusive_group(coin).is_none_or(|group| !occupied.contains(group))
                && lucky.is_none_or(|want| has_lucky_level(pkg, coin, want))
        })
        .map(|(&id, _)| id)
        .collect::<Vec<_>>();
    let next = *candidates.get(rng_below(rng, candidates.len()))?;
    if let Some(group) = exclusive_group(&records[next]) {
        occupied.insert(group);
    }
    Some(next)
}

fn draw_event(seq: i64, result: &CopperDraw) -> Value {
    pending_event("DRAW_COPPER", seq, json!({"drawCopper": result}))
}

fn record_exchanges(
    state: &mut PlayerState, pkg: &Package, coins: &BTreeMap<&str, Record<'_>>, result: &CopperDraw,
) -> RuleResult {
    for exchange in &result.exchange_info {
        let coin = exchange["gain"].as_str().and_then(|id| coins.get(id))
            .or_internal("变化后的通宝缺少配置")?;
        record_coin(state, coin)?;
        record_noninitial_coin(state, pkg, coin);
    }
    Ok(())
}

pub(in crate::rlv2) fn enter_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
    floor: i64,
) -> RuleResult<Value> {
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    initial_bag(state, pkg, current, &coins, now)?;
    crate::ext::ext_set(state, REDRAWS, json!(0))?;
    current["module"]["copper"]["redrawCost"] = json!(0);
    current["module"]["copper"]["redrawFreezeCnt"] = json!(0);
    let freeze = native_growth::run(state, pkg, THEME, Growth::KeepCopper) > 0;
    current["module"]["copper"]["redrawFreeze"] = json!(freeze);
    gain_floor_wrath(state, pkg, current, floor)?;
    draw_for_transition(state, pkg, current, now, &format!("floor|{floor}"))
}

pub(in crate::rlv2) fn draw_for_transition(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
    transition: &str,
) -> RuleResult<Value> {
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    initial_bag(state, pkg, current, &coins, now)?;
    current["module"]["copper"]["redrawFreezeCnt"] = json!(0);
    let seq = next_event_index(state)?;
    let roll = random::keyed(state, current, "copper-draw", &format!("{transition}|{seq}"));
    let result = draw(
        pkg,
        &module,
        &coins,
        current,
        &BTreeSet::new(),
        transition == "sky-enter",
        roll,
    )?;
    record_exchanges(state, pkg, &coins, &result)?;
    Ok(draw_event(seq, &result))
}

fn gain_floor_wrath(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    floor: i64,
) -> RuleResult {
    let difficulty = difficulty_effects::current(pkg,current);
    let wrath_count = current["module"]["wrath"]["wraths"].as_array()
        .map_or(0, Vec::len);
    current["module"]["wrath"]["newWrath"] = json!(-1);
    let floors = copper_rules(pkg).and_then(|v|v["wrathFloors"].get(usize::from(difficulty.enabled("wrath.strong"))))
        .and_then(Value::as_array);
    if !floors.is_some_and(|values|wrath_count < values.len() && values.iter().any(|f|f.as_i64()==Some(floor))) {
        return Ok(());
    }
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let hidden = module
        .table("ModuleConsts")
        .and_then(|row| row.str("HiddenWrathType"));
    let active: BTreeSet<_> = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|item| item.as_str().and_then(|id| rows.get(id))?.str("Group"))
        .collect();
    let level = difficulty.count("wrath.phase");
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (id, row) in rows {
        if row.i64("Level") != Some(level) || row.bool("IsPacified") == Some(true) {
            continue;
        }
        if let Some(group) = row
            .str("Group")
            .filter(|group| Some(*group) != hidden && !active.contains(group))
        {
            groups.entry(group).or_default().push(id);
        }
    }
    let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("wrath|{floor}")));
    if let Some(entries) = groups.values().nth(rng_below(&mut rng, groups.len())) {
        gain_wrath(
            state,
            pkg,
            current,
            entries[rng_below(&mut rng, entries.len())],
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) fn gain_wrath(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
) -> RuleResult {
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let row = some_or!(rows.get(id), return Ok(()));
    let active = current["module"]["wrath"]["wraths"].as_array_mut().or_internal("岁时状态缺失")?;
    if let Some(index) = active.iter().position(|value| {
        value
            .as_str()
            .and_then(|id| rows.get(id))
            .is_some_and(|old| old.str("Group") == row.str("Group"))
    }) {
        if !row.require_bool("IsPacified")? {
            return Ok(());
        }
        active[index] = json!(id);
        current["module"]["wrath"]["newWrath"] = json!(index);
    } else {
        active.push(json!(id));
        let index = active.len() - 1;
        current["module"]["wrath"]["newWrath"] = json!(index);
    }
    let archive_id = if id.starts_with("rogue_5_wrath_1_") {
        id.split('_').take(5).collect::<Vec<_>>().join("_")
    } else {
        id.to_owned()
    };
    super::super::settle::note_discovery(state, "wrath", &archive_id)
}

pub(in crate::rlv2) fn pacify(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let group = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|v| rows.get(v.as_str()?))
        .find(|row| row.bool("IsPacified") == Some(false))
        .and_then(|row| row.str("Group"));
    if let Some((id, _)) = rows.iter().find(|(_, row)| {
        group.is_some() && row.str("Group") == group && row.bool("IsPacified") == Some(true)
    }) {
        gain_wrath(state, pkg, current, id)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn offer_coin(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult {
    let module = some_or!(document(pkg, "Copper"), return Ok(()));
    let coins = records(&module, "CopperData");
    let replacement = copper_replacement(&module, id);
    let id = replacement.unwrap_or(id);
    let Some(row) = coins.get(id) else {
        if replacement.is_some() {
            return Err(RuleError::bad_request("原包通宝置换映射指向不存在的通宝；未扣除资产"));
        }
        return Ok(());
    };
    let seq = next_event_index(state)?;
    let mut rng = SeededRng::new(crate::rlv2::random::keyed(
        state, current, "copper-gain", &format!("{id}|{seq}"),
    ));
    let difficulty = difficulty_effects::current(pkg,current);
    let rate = match (difficulty.gild_grade(), copper_rules(pkg)) {
        (Some(label), Some(profile)) => Some(profile["gildChance"].get(label).and_then(Value::as_f64)
            .or_internal("缺少当前难度的通宝鎏金概率")?),
        _ => None,
    };
    let mut proposed = id;
    let fixed = match current["game"]["predefined"].as_str() {
        Some(challenge @ ("rogue_5_challenge_05" | "rogue_5_challenge_06")) =>
            Some(starting_gild(pkg, challenge)?),
        _ => None,
    };
    if replacement.is_none() && row.str("GildTypeId").is_none_or(str::is_empty)
        && (fixed.is_some() || rate.is_some_and(|n| rng_chance(&mut rng,n)))
    {
        let detail = common::theme_detail(pkg, THEME)?;
        let variants = gilded_variants(&detail, &coins, id, fixed, now)?;
        RuleError::internal_if(variants.is_empty(), "通宝缺少已开放的品相")?;
        proposed = variants[rng_below(&mut rng, variants.len())];
    }
    let mut pending = PendingQueue::take(player);
    let after = pending.as_slice()
        .iter()
        .take_while(|event| event["type"].as_str() == Some("CHANGE_COPPER"))
        .count();
    pending.insert(
        after,
        pending_event(
            "CHANGE_COPPER",
            seq,
            json!({"changeCopper": {"newCopper": proposed}}),
        ),
    );
    pending.resume(player);
    Ok(())
}

pub(in crate::rlv2) fn gild_event(
    state: &mut PlayerState,
    pkg: &Package,
    description: &str,
    all: bool,
    origin: &Value,
    next_scene: &str,
) -> RuleResult<Value> {
    RuleError::internal_if(next_scene.is_empty(), "筹谋续幕缺失")?;
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let id = if all && description.contains("随机品相") {
        None
    } else {
        let (_, gild) = records(&module, "CopperGildTypeData")
            .into_iter()
            .find(|(_, row)| {
                row.str("GildName").is_some_and(|name| {
                    !name.is_empty() && description.contains(&format!("品相：{name}"))
                })
            }).or_internal("筹谋选项缺少品相")?;
        Some(gild.str("GildTypeId").or_internal("品相编号缺失")?)
    };
    let cost = [3, 6, 10]
        .into_iter()
        .find(|cost| description.contains(&format!("{cost}</>源石锭")))
        .unwrap_or(0);
    let seq = next_event_index(state)?;
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "copperGild", &format!("e_{seq}")],
        json!({"all": all, "origin": origin, "nextScene": next_scene}),
    )?;
    Ok(pending_event(
        "GILD_COPPER",
        seq,
        json!({"gildCopper": {"type": id, "cost": cost, "priceId": GOLD}}),
    ))
}

fn prepare_redraw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    module: &Record<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    freeze_indexes: &[String],
    now: i64,
) -> RuleResult<CopperDraw> {
    RuleError::reject_if(current["player"]["state"] != "WAIT_MOVE", "当前不能重投通宝")?;
    initial_bag(state, pkg, current, coins, now)?;
    use crate::rlv2::economy::{NativeResource, ResourceQuote, SpendKind};
    let frozen: BTreeSet<_> = freeze_indexes.iter().map(String::as_str).collect();
    let copper = &current["module"]["copper"];
    let consts = module.table("ModuleConsts").or_internal("通宝常量缺失")?;
    let freeze_costs = consts.list("CopperDrawFreezeCostCount");
    let limit = freeze_costs.as_ref().map_or(0, |costs| costs.len());
    if frozen.len() != freeze_indexes.len()
        || frozen.len() > limit
        || frozen.iter().any(|index| !drawn(&copper["bag"][*index]))
        || (!frozen.is_empty() && copper["redrawFreeze"].as_bool() != Some(true))
    {
        return Err(RuleError::bad_request("留钱选择无效"));
    }
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let mut quote = ResourceQuote::default();
    let gold_cost = if frozen.is_empty() {
        0
    } else {
        let freeze_id = consts.nonempty_str("CopperDrawFreezeCostItemId").or_bad_request("原包缺少留钱币种")?;
        let price = freeze_costs.and_then(|costs| costs.i64(frozen.len() - 1))
            .or_bad_request("留钱数量无效")?;
        let is_gold = NativeResource::Gold.id(&detail) == Some(freeze_id);
        quote.add(if is_gold { SpendKind::Gold } else { SpendKind::Consumable(freeze_id.to_owned()) }, price)?;
        if is_gold { price } else { 0 }
    };
    let used = crate::ext::ext_get_i64(state, REDRAWS).unwrap_or(0).max(0);
    let cost = redraw_cost(pkg,current,used).or_bad_request("当前内容未提供本次重投的票券数")?;
    let next_cost = redraw_cost(pkg,current,used+1).or_bad_request("当前内容未提供重投后的票券报价")?;
    quote.add(SpendKind::Consumable(NativeResource::Divination.require(&detail)?.to_owned()), cost)?;
    RuleError::reject_if(!quote.can_pay_parts(&current["player"], current), "票券或源石锭不足")?;
    let seq = next_event_index(state)?;
    let zone = current["player"]["cursor"]["zone"].i64_or_zero().to_string();
    let sky = current["map"]["zones"][zone]["type"] == "SP";
    let roll = random::keyed(state, current, "copper-draw", &format!("redraw|{seq}|{used}"));
    let result = draw(
        pkg,
        module,
        coins,
        current,
        &frozen,
        sky,
        roll,
    )?;
    record_exchanges(state, pkg, coins, &result)?;
    let mut player = current["player"].take();
    quote.pay_parts(&mut player, current)?;
    current["player"] = player;
    if !frozen.is_empty() {
        super::super::collection::freeze_copper(state, pkg, now, frozen.len() as i64)?;
    }
    if gold_cost > 0 {
        run_counter_add(state, &["goldSpent"], gold_cost);
    }
    crate::ext::ext_set(state, REDRAWS, json!(used + 1))?;
    run_counter_add(state, &["bandProgress", "redraws"], 1);
    current["module"]["copper"]["redrawCost"] = json!(next_cost);
    current["module"]["copper"]["redrawFreezeCnt"] = json!(frozen.len());
    let event = draw_event(seq, &result);
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.prepend(event);
    pending.install(&mut current["player"]);
    Ok(result)
}

fn settle_draw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    event: &Value,
    now: i64,
) -> RuleResult {
    let draw = &event["content"]["drawCopper"];
    apply_draw_rewards(state, pkg, coins, current, draw, now)?;
    super::super::rogue_5_combat::confirm_divine_draw(state, pkg, current, draw, now)?;
    run_counter_add(state, &["copperDraws"], 1);
    Ok(())
}

pub fn copper_command(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    command: &CopperCommand,
) -> RuleResult<CopperDraw> {
    RuleError::reject_if(current_theme(state).as_deref() != Some(THEME), "当前没有界园探索")?;
    let mut candidate = state.fork();
    let mut current = candidate.get(&["rlv2", "current"]).or_internal("界园状态缺失")?;
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    let mut result = CopperDraw::default();
    match command {
        CopperCommand::Redraw { freeze_indexes } => {
            let front = &current["player"]["pending"][0];
            RuleError::reject_if(divine::pending(&mut candidate, front), "事件投钱检定不能重投")?;
            if front["type"] == "DRAW_COPPER" {
                // 连投时先按旧钱盒结算上一次投钱，留钱不会在下一次重复触发。
                let event = remove_event(&mut current, "DRAW_COPPER")?;
                settle_draw(&mut candidate, pkg, &coins, &mut current, &event, now)?;
                current["player"]["state"] = json!("WAIT_MOVE");
            }
            result = prepare_redraw(
                &mut candidate,
                pkg,
                &module,
                &coins,
                &mut current,
                freeze_indexes,
                now,
            )?;
        }
        CopperCommand::ConfirmDraw => {
            let event = remove_event(&mut current, "DRAW_COPPER")?;
            if divine::confirm(&mut candidate, pkg, &mut current, &event, now)? {
                candidate.save_part("buff", &current["buff"])?;
            } else {
                settle_draw(&mut candidate, pkg, &coins, &mut current, &event, now)?;
            }
        }
        CopperCommand::Change { index } => {
            let event = remove_event(&mut current, "CHANGE_COPPER")?;
            if !index.is_empty() {
                let proposed = event["content"]["changeCopper"]["newCopper"].as_str().or_internal("新通宝缺失")?;
                let id = copper_replacement(&module, proposed).unwrap_or(proposed);
                let item = current
                    .pointer_mut("/module/copper/bag")
                    .and_then(Value::as_object_mut)
                    .and_then(|bag| bag.get_mut(index)).or_bad_request("通宝不存在")?;
                let coin = coins.get(id).or_internal("通宝内容缺失")?;
                let lost = std::mem::replace(item, coin_instance(pkg, coin, id, now));
                coin_lost(&mut candidate, pkg, &coins, &mut current, &lost, now)?;
                for item in current["module"]["copper"]["bag"].as_object_mut().unwrap().values_mut() {
                    let Some(row) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
                    for buff in coin_buffs(pkg, row) {
                        if buff.key == "copper_unlock_layer" && buff.text("trig_layer").as_deref() == Some("COPPER_CHANGE") {
                            advance_layer(item, &buff);
                        }
                    }
                }
                coin_gained(&mut candidate, pkg, coin, &mut current, now, CoinReceipt::Added)?;
                let change_rewards = held_buffs(pkg, &current)
                    .into_iter()
                    .filter(|buff| buff.key == "copper_change_reward");
                apply_reward_buffs(&mut candidate, pkg, &mut current, change_rewards, 0, now)?;
            }
        }
        CopperCommand::Gild { choice, leave } => {
            let event = remove_event(&mut current, "GILD_COPPER")?;
            let index = event["index"].str_or_empty();
            let path = &["rlv2", "run", "copperGild", index];
            let mut action = crate::ext::ext_get(&mut candidate, path).or_internal("筹谋场景记录缺失")?;
            crate::ext::ext_remove(&mut candidate, path)?;
            if *leave {
                // 取消选钱只返回原幕，真正离开节点时才处理层尾和最后一烛。
                let origin = action["origin"].take();
                RuleError::internal_if(origin["type"] != "SCENE", "筹谋原场景缺失")?;
                let mut pending = PendingQueue::take(&mut current["player"]);
                pending.prepend(origin);
                pending.resume(&mut current["player"]);
                candidate.save_part("player", current["player"].take())?;
                *state = candidate;
                return Ok(result);
            } else {
                let gild = &event["content"]["gildCopper"];
                let cost = gild["cost"].i64_or_zero().max(0);
                RuleError::reject_if(current["player"]["property"]["gold"].i64_or_zero() < cost, "源石锭不足")?;
                let id = gild["type"].as_str();
                let mut rng = SeededRng::new(random::keyed(&mut candidate, &current, "copper-gild", index));
                let detail = common::theme_detail(pkg, THEME)?;
                let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("通宝钱盒缺失")?;
                let change_all = action["all"].as_bool() == Some(true);
                let indexes = if change_all {
                    bag.keys().cloned().collect::<Vec<_>>()
                } else {
                    vec![choice
                        .as_deref().filter(|k| bag.contains_key(*k)).or_bad_request("请选择通宝")?
                        .to_owned()]
                };
                let mut changed = Vec::new();
                for index in indexes {
                    let item = &mut bag[&index];
                    let old = item["id"].as_str().or_internal("钱盒缺少通宝编号")?;
                    if !change_all {
                        let row = detail.dict_record("Items", old).or_internal("通宝缺少物品配置")?;
                        RuleError::reject_if(!row.require_bool("CanSacrifice")?, "该通宝不能单独附着品相")?;
                    }
                    let variants = gilded_variants(&detail, &coins, old, id, now)?;
                    if !variants.is_empty() {
                        let next = variants[rng_below(&mut rng, variants.len())];
                        item["id"] = json!(next);
                        item["isDrawn"] = json!(false);
                        changed.push(&coins[next]);
                    }
                }
                RuleError::reject_if(changed.is_empty(), "没有可以附着该品相的通宝")?;
                add_property_i64(&mut current["player"], "gold", -cost);
                if cost > 0 {
                    run_counter_add(&mut candidate, &["goldSpent"], cost);
                }
                for coin in changed {
                    coin_gained(&mut candidate, pkg, coin, &mut current, now, CoinReceipt::Used)?;
                }
                // 后续价格逐次提高，应用本次花费及品相效果后再判断可选性。
                let next_scene = action["nextScene"].as_str().or_internal("筹谋续幕缺失")?;
                let seq = next_event_index(&mut candidate)?;
                let continuation = super::super::choice::chain_scene_event(crate::rlv2::catalog::loaded(pkg)?.menus(),
                    &detail, &current, &current["player"], next_scene, seq,
                )?;
                let mut pending = PendingQueue::take(&mut current["player"]);
                pending.prepend(continuation);
                pending.resume(&mut current["player"]);
            }
        }
    }
    PendingQueue::take(&mut current["player"]).resume(&mut current["player"]);
    let owned = lucky_counts(pkg, &current, None, false);
    if let Some(bag) = current["module"]["copper"]["bag"].as_object_mut() {
        for item in bag.values_mut() {
            let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
            for buff in coin_buffs(pkg, coin) {
                if buff.key == "copper_unlock_layer" && buff.text("trig_layer").as_deref() == Some("COPPER_OWN") {
                    let count = buff.text("lucky_level").and_then(|kind| owned.get(kind.as_str()).copied()).unwrap_or(0);
                    let min = buff.num("min").unwrap_or_default() as i64;
                    let max = buff.num("max").unwrap_or_default() as i64;
                    item["layer"] = json!(count.max(min).min(max));
                }
            }
        }
    }
    super::super::rogue_5_combat::update_copper_owned(pkg, &mut current);
    let map_before = current["map"].clone();
    project_node_refresh(pkg, &mut current);
    if current["map"] != map_before {
        candidate.save_part("map", current["map"].take())?;
    }
    candidate.save_part("player", current["player"].take())?;
    candidate.save_part("module", current["module"].take())?;
    candidate.save_part("inventory", current["inventory"].take())?;
    super::super::rogue_5_progress::update_challenge(&mut candidate, pkg)?;
    crate::rlv2::endbook::note_current_scene(&mut candidate, pkg, now)?;
    *state = candidate;
    Ok(result)
}

fn remove_event(current: &mut Value, kind: &str) -> RuleResult<Value> {
    let player = &mut current["player"];
    let mut pending = PendingQueue::take(player);
    let event = pending.pop_front(kind)?;
    pending.install(player);
    Ok(event)
}

fn coin_lost(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    item: &Value,
    now: i64,
) -> RuleResult {
    let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { return Ok(()) };
    let buffs = coin_buffs(pkg, coin).into_iter()
        .filter(|buff| buff.text("trig_type").as_deref() == Some("COST"));
    apply_reward_buffs(state, pkg, current, buffs, item["layer"].i64_or_zero(), now)
}

fn immediate_cost(player: &Value, id: &str, count: i64) -> i64 {
    let property = &player["property"];
    let available = match id {
        GOLD => property["gold"].i64_or_zero(),
        "rogue_5_hp" => property["hp"]["current"].as_i64().unwrap_or(1).saturating_sub(1),
        _ => count,
    };
    count.min(available).max(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CoinReceipt {
    Initial,
    Added,
    Used,
}

fn record_noninitial_coin(state: &mut PlayerState, pkg: &Package, coin: &Record<'_>) {
    if has_lucky_level(pkg, coin, "LOW") {
        run_counter_add(state, &["bandProgress", "lowCoins"], 1);
    }
}

fn coin_gained(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coin: &Record<'_>,
    current: &mut Value,
    now: i64,
    receipt: CoinReceipt,
) -> RuleResult {
    record_coin(state, coin)?;
    if receipt == CoinReceipt::Added {
        record_noninitial_coin(state, pkg, coin);
    }
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let gain_buffs = if receipt != CoinReceipt::Used {
        held_buffs(pkg, current)
    } else {
        Vec::new()
    };
    let mut player = current["player"].take();
    let sky = player["cursor"]["zone"].as_i64().is_some_and(|zone| {
        current["map"]["zones"][zone.to_string()]["type"].as_str() == Some("SP")
    });
    for buff in coin_buffs(pkg, coin) {
        let count = buff.num("count").unwrap_or(1.0) as i64;
        let Some(id) = buff.text("id") else { continue };
        match buff.key.as_str() {
            "immediate_reward" | "immediate_cost"
                if buff.text("trig_type").as_deref() == Some("GAIN")
                    && (buff.text("zone_type").as_deref() != Some("SPZONE") || sky) =>
            {
                let count = if buff.key == "immediate_cost" {
                    -immediate_cost(&player, &id, count)
                } else {
                    count
                };
                RunRewards::new(pkg, THEME, &detail, now).give(state, &mut player, current, &id, count)?;
            }
            "secret_into_reward_once"
                if !sky && buff.text("trig_type").as_deref() == Some("GAIN") =>
            {
                consumable_add(current, &id, count);
            }
            _ => {}
        }
    }
    let rewards = RunRewards::new(pkg, THEME, &detail, now);
    for buff in gain_buffs.into_iter().filter(|buff| buff.key == "copper_gain_reward") {
        if !buff.label_value("lucky_level").is_some_and(|level| has_lucky_level(pkg, coin, level)) {
            continue;
        }
        let id = buff.label_value("id").or_internal("原包通宝入盒奖励缺少物品编号")?;
        let count = buff.num("count").filter(|n| n.fract() == 0.0 && *n > 0.0 && *n < i64::MAX as f64)
            .or_internal("原包通宝入盒奖励数量无效")?;
        rewards.give(state, &mut player, current, id, count as i64)?;
    }
    current["player"] = player;
    Ok(())
}

fn apply_draw_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    draw: &Value,
    now: i64,
) -> RuleResult {
    // Confirmation settles the already selected slots before redraw can change the bag.
    let fresh = fresh_draw_coins(coins, current, draw);
    let sky = current["player"]["cursor"]["zone"].as_i64()
        .is_some_and(|zone| super::super::portal::is_sky_zone(current, zone));
    let mut effects = Vec::new();
    for coin in &fresh {
        let buffs = draw_coin_buffs(pkg, coin, sky);
        let pair = paired_draw_gold(pkg, &buffs, &fresh)?;
        for (index, buff) in buffs.into_iter().enumerate() {
            if let Some((cost, reward, gross, rebate)) = pair {
                if index == cost {
                    effects.push(RewardEffect::PairedGold { gross, rebate });
                    continue;
                }
                if index == reward {
                    continue;
                }
            }
            effects.push(RewardEffect::Native(buff));
        }
    }
    apply_reward_effects(state, pkg, current, effects, 0, now)
}

fn fresh_draw_coins<'a, 'b>(
    coins: &'a BTreeMap<&str, Record<'b>>, current: &Value, draw: &Value,
) -> Vec<&'a Record<'b>> {
    let mut seen = BTreeSet::new();
    draw["copper"].array_items()
        .filter_map(Value::as_str)
        .filter(|index| draw["hitReason"][index].as_i64() != Some(2) && seen.insert(*index))
        .filter_map(|index| current["module"]["copper"]["bag"][index]["id"].as_str())
        .filter_map(|id| coins.get(id))
        .collect()
}

fn paired_draw_gold(
    pkg: &Package,
    buffs: &[RelicBuff],
    fresh: &[&Record<'_>],
) -> RuleResult<Option<(usize, usize, i64, i64)>> {
    let mut cost = None;
    let mut reward = None;
    for (index, buff) in buffs.iter().enumerate() {
        let extra = buff.label_value("extra_cond_lucky_level_drawn");
        let per = buff.label_value("per_lucky_level_drawn");
        if extra.is_none() && per.is_none() {
            continue;
        }
        RuleError::internal_if(buff.label_value("id") != Some(GOLD), "通宝条件报价不是原生源石锭")?;
        let quantity = |key| buff.num(key)
            .filter(|n| n.is_finite() && *n > 0.0 && n.fract() == 0.0 && *n <= f64::from(i32::MAX))
            .map(|n| n as i64).or_internal("原包通宝条件报价数量无效");
        match (buff.key.as_str(), extra, per) {
            ("immediate_cost", Some(kind), None) if cost.is_none() => {
                cost = Some((index, kind, quantity("count")?, quantity("count_extra")?));
            }
            ("immediate_reward", None, Some(kind)) if reward.is_none() => {
                reward = Some((index, kind, quantity("count")?));
            }
            _ => return Err(RuleError::internal("原包通宝条件报价不明确")),
        }
    }
    match (cost, reward) {
        (None, None) => Ok(None),
        (Some((cost_index, kind, gross, extra)), Some((reward_index, reward_kind, rebate)))
            if matches!(kind, "LOW" | "MID" | "HIGH") && kind == reward_kind && extra == rebate =>
        {
            let units = fresh.iter().filter(|coin| has_lucky_level(pkg, coin, kind)).count() as i64;
            Ok(Some((cost_index, reward_index, gross, rebate.saturating_mul(units))))
        }
        _ => Err(RuleError::internal("原包通宝费用和返还条件不配对")),
    }
}

pub(in crate::rlv2) fn newly_drawn_buffs(pkg: &Package, current: &Value, draw: &Value) -> Vec<RelicBuff> {
    let Some(module) = document(pkg, "Copper") else { return Vec::new() };
    drawn_buffs(pkg, &records(&module, "CopperData"), current, draw)
}

fn drawn_buffs(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &Value,
    draw: &Value,
) -> Vec<RelicBuff> {
    let sky = current["player"]["cursor"]["zone"].as_i64()
        .is_some_and(|zone| super::super::portal::is_sky_zone(current, zone));
    fresh_draw_coins(coins, current, draw).into_iter()
        .flat_map(|coin| draw_coin_buffs(pkg, coin, sky))
        .collect()
}

fn draw_coin_buffs(pkg: &Package, coin: &Record<'_>, sky: bool) -> Vec<RelicBuff> {
    coin_buffs(pkg, coin).into_iter().filter(|buff| {
            let zone = buff.text("zone_type");
            // 690cf020 中鸿蒙开荒的界园票券效果省略了 trig_type。
            let on_draw = match buff.text("trig_type").as_deref() {
                Some("TAKE_OUT") => true,
                None => buff.key == "immediate_reward" && zone.as_deref() == Some("NORMAL"),
                _ => false,
            };
            on_draw && match zone.as_deref() {
                Some("NORMAL") => !sky,
                Some("SPZONE") => sky,
                _ => true,
            }
        })
        .collect()
}

pub(in crate::rlv2) fn lucky_counts(
    pkg: &Package,
    current: &Value,
    slots: Option<&[Value]>,
    drawn_only: bool,
) -> BTreeMap<&'static str, i64> {
    let mut counts = BTreeMap::new();
    let Some(module) = document(pkg, "Copper") else { return counts };
    let Some(bag) = current["module"]["copper"]["bag"].as_object() else { return counts };
    let coins = records(&module, "CopperData");
    for (index, item) in bag {
        if drawn_only && !drawn(item)
            || slots.is_some_and(|slots| !slots.iter().any(|slot| slot.as_str() == Some(index)))
        {
            continue;
        }
        let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
        for kind in ["LOW", "MID", "HIGH"] {
            if has_lucky_level(pkg, coin, kind) {
                *counts.entry(kind).or_insert(0) += 1;
            }
        }
    }
    counts
}

enum RewardEffect {
    Native(RelicBuff),
    PairedGold { gross: i64, rebate: i64 },
}

fn apply_reward_buffs(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    buffs: impl Iterator<Item = RelicBuff>,
    layer: i64,
    now: i64,
) -> RuleResult {
    apply_reward_effects(state, pkg, current, buffs.map(RewardEffect::Native), layer, now)
}

fn apply_reward_effects(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    effects: impl IntoIterator<Item = RewardEffect>,
    layer: i64,
    now: i64,
) -> RuleResult {
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let grant = RunRewards::new(pkg, THEME, &detail, now);
    let mut player = current["player"].take();
    for effect in effects {
        let gold = player["property"]["gold"].i64_or_zero().max(0);
        let buff = match effect {
            RewardEffect::Native(buff) => buff,
            RewardEffect::PairedGold { gross, rebate } => {
                // count_extra names the same credit as the reward row;
                // never grant both. Retain the existing cost-first balance
                // floor: the package does not specify taking credit against it.
                let paid = gross.min(gold);
                if paid > 0 {
                    grant.give(state, &mut player, current, GOLD, -paid)?;
                }
                if rebate > 0 {
                    grant.give(state, &mut player, current, GOLD, rebate)?;
                }
                continue;
            }
        };
        let count = buff.num("count").unwrap_or(1.) as i64;
        let (id, count) = match buff.key.as_str() {
            "immediate_reward" | "copper_change_reward" => (buff.text("id"), count),
            "immediate_cost" => {
                let Some(id) = buff.text("id") else { continue };
                let cost = immediate_cost(&player, &id, count);
                (Some(id), -cost)
            }
            "secret_into_reward_once" if buff.text("id").as_deref() == Some("rogue_5_copper_buff_U_6_sp") => {
                let path = &["rlv2", "run", "sky", "copperReveal"];
                let pending = crate::ext::ext_get_i64(state, path).unwrap_or_default();
                crate::ext::ext_set_i64(state, path, pending.saturating_add(count))?;
                continue;
            }
            "count_a_extra_b" if buff.text("id_a").as_deref() == Some(GOLD) => {
                let divisor = buff.num("divisor").unwrap_or(1.).max(1.) as i64;
                let limit = buff.num("limit_max").unwrap_or(f64::MAX) as i64;
                (buff.text("id_b"), (gold / divisor).min(limit))
            }
            "copper_layer_reward" => (buff.text("id"), layer * count),
            "convert_a_to_b" => {
                let Some(source) = buff.text("id_a") else { continue };
                let available = match source.as_str() {
                    GOLD => gold,
                    "rogue_5_hp" => (player["property"]["hp"]["current"].as_i64().unwrap_or(1) - 1).max(0),
                    _ => continue,
                };
                let cost = available.min(buff.num("limit_cost").unwrap_or(f64::MAX) as i64);
                if cost <= 0 { continue }
                grant.give(state, &mut player, current, &source, -cost)?;
                let per = buff.num("per_a").unwrap_or(1.).max(1.) as i64;
                (buff.text("id_b"), cost / per * buff.num("per_b").unwrap_or(1.) as i64)
            }
            _ => continue,
        };
        let Some(id) = id.filter(|_| count != 0) else { continue };
        if matches!(id.as_str(), "pool_relic_rdm" | "pool_battle_1") {
            let random = crate::rlv2::random::draw(state, current, "coin-relic", &id)?;
            for relic in rogue_5_mechanics::pick_relics(state, &detail, current, false, random, count as usize)? {
                grant.give(state, &mut player, current, &relic, 1)?;
            }
            continue;
        }
        grant.give(state, &mut player, current, &id, count)?;
        if id == GOLD {
            player["property"]["gold"] =
                json!(player["property"]["gold"].i64_or_zero().max(0));
        }
    }
    current["player"] = player;
    Ok(())
}

pub(in crate::rlv2) fn active_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    let module = some_or!(document(pkg, "Copper"), return Vec::new());
    let coins = records(&module, "CopperData");
    current["module"]["copper"]["bag"].as_object()
        .into_iter()
        .flat_map(|bag| bag.values())
        .flat_map(|item| {
            item["id"]
                .as_str()
                .and_then(|id| coins.get(id))
                .into_iter()
                .flat_map(|coin| coin_buffs(pkg, coin))
                .filter(move |buff| match buff.text("trig_type").as_deref() {
                    Some("TAKE_OUT") => drawn(item),
                    Some("GAIN") => matches!(
                        buff.key.as_str(),
                        "node_finish_reward" | "battle_extra_drop" | "node_extra_exp" | "unlock_system"
                            | "expedition_extra_pool_reward"
                    ),
                    _ => false,
                })
        })
        .collect()
}

pub(in crate::rlv2) fn gain_count(pkg: &Package, current: &Value, id: &str, count: i64) -> i64 {
    if count <= 0 || !matches!(id, GOLD | "rogue_5_shield" | "rogue_5_population") {
        return count;
    }
    active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "extra_gain_on_gain_add"
            && buff.text("id1").as_deref() == Some(id)
            && buff.text("id2").as_deref() == Some(id))
        .filter_map(|buff| buff.num("add"))
        .fold(count, |total, add| total.saturating_add(add as i64))
}

pub(in crate::rlv2) fn grant_nonbattle_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    now: i64,
) -> RuleResult {
    let zone = current["player"]["cursor"]["zone"].i64_or_zero();
    let key = if super::super::portal::is_sky_zone(current, zone) { "node_sky" } else { "node" };
    let mut player = current["player"].take();
    for buff in active_buffs(pkg, current) {
        if buff.key != "node_finish_reward" || buff.text(key).as_deref() != Some("NOBAT") {
            continue;
        }
        let Some(id) = buff.text("id") else { continue };
        let count = buff.num("count").unwrap_or(1.0) as i64;
        RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
    }
    current["player"] = player;
    Ok(())
}

fn sculpture_tickets(pkg: &Package, current: &Value, deaths: i64) -> i64 {
    if deaths <= 0 { return 0; }
    let Some(module) = document(pkg, "Copper") else { return 0; };
    let rows = records(&module, "CopperData");
    let ticket_per_death = current["module"]["copper"]["bag"].object_values()
        .filter(|item| drawn(item))
        .filter_map(|item| rows.get(item["id"].as_str()?))
        .filter_map(|row| {
            let buffs = coin_buffs(pkg, row);
            buffs.iter().any(|buff| {
                buff.key == "global_buff_normal"
                    && buff.label_value("trig_type") == Some("TAKE_OUT")
                    && buff.label_value("key") == Some("rogue_5_trap_rgdysm_dead_log")
                    && buff.label_value("selector.char") == Some(super::combat::SCULPTURE)
                    && buff.label_value("selector.profession") == Some("trap")
            }).then_some(())?;
            buffs.iter().find_map(|buff| {
                if buff.key != "battle_event_drop_extra"
                    || buff.label_value("trig_type") != Some("TAKE_OUT")
                    || buff.label_value("id") != Some(TICKET)
                    || buff.num("drop_event_index").unwrap_or_default() != 0.0
                {
                    return None;
                }
                let count = buff.num("count")?;
                (count.is_finite() && count > 0.0 && count.fract() == 0.0).then_some(count as i64)
            })
        }).fold(0_i64, i64::saturating_add);
    deaths.saturating_mul(ticket_per_death)
}

pub(in crate::rlv2) fn battle_drops(
    pkg: &Package,
    current: &Value,
    rewards: &mut Vec<Value>,
    include_ordinary: bool,
    sculpture_deaths: i64,
) -> Option<usize> {
    let first = rewards.len();
    let mut drops = BTreeMap::<String, i64>::new();
    if include_ordinary {
        for buff in active_buffs(pkg, current) {
            if buff.key == "battle_extra_drop" {
                if let Some(id) = buff.text("id") {
                    *drops.entry(id).or_default() += buff.num("count").unwrap_or(1.0) as i64;
                }
            }
        }
    }
    let extra = sculpture_tickets(pkg, current, sculpture_deaths);
    if extra > 0 {
        let tickets = drops.entry(TICKET.to_owned()).or_default();
        *tickets = tickets.saturating_add(extra);
    }
    for (id, count) in drops {
        if count > 0 {
            rewards.push(json!({
                "index": rewards.len(),
                "done": 0,
                "exDrop": true,
                "exDropSrc": "COPPER_EXTRA",
                "items": [{"id": id, "count": count, "sub": 0}],
            }));
        }
    }
    (first < rewards.len()).then_some(first)
}

fn exclusive_group<'a>(coin: &Record<'a>) -> Option<&'a str> {
    let group = coin.nonempty_str("GroupId")?;
    (!group.starts_with("rogue_5_copper_B_") && group != "rogue_5_copper_S_4").then_some(group)
}

fn occupied_groups<'a>(current: &Value, coins: &BTreeMap<&str, Record<'a>>) -> BTreeSet<&'a str> {
    current["module"]["copper"]["bag"].object_values()
        .filter_map(|item| exclusive_group(coins.get(item["id"].as_str()?)?))
        .collect()
}

fn ordinary_coin(id: &str) -> bool {
    let Some(code) = id.strip_prefix("rogue_5_copper_").and_then(|s| s.strip_suffix("_a")) else {
        return false;
    };
    // 《藏钱木盒》中的初始专属、奇遇专属和升级产物不通过普通掉落或购买获得。
    !matches!(code, "B_01" | "B_02" | "B_03" | "B_04" | "B_05" | "R_06" | "S_4" | "U_3"
        | "U_2" | "U_4" | "U_6" | "U_8" | "U_9")
}

fn coin_candidates<'a>(pkg: &Package, detail: &Record<'a>, current: &Value) -> Vec<(&'a str, i64)> {
    let Some(module) = document(pkg, "Copper") else { return Vec::new() };
    let coins = records(&module, "CopperData");
    let occupied = occupied_groups(current, &coins);
    records(detail, "Items").into_iter().filter_map(|(id, row)| {
        if !ordinary_coin(id) || exclusive_group(coins.get(id)?).is_some_and(|group| occupied.contains(group)) {
            return None;
        }
        Some((id, row.i64("Rarity")?))
    }).collect()
}

pub(in crate::rlv2) fn stock_coin(
    pkg: &Package, current: &Value, roll: u64, pay_hp: bool,
) -> Option<(String, i64)> {
    // CanSacrifice 只限制筹谋。价格取《藏钱木盒》逐项标价，三枚通宝的售价高于稀有度通价。
    let detail = pkg.rogue_detail(THEME)?;
    let offers = coin_candidates(pkg, &detail, current).into_iter().filter_map(|(id, rarity)| {
        let (gold, hp) = match id {
            "rogue_5_copper_R_03_a" | "rogue_5_copper_R_08_a" | "rogue_5_copper_R_09_a" => return None,
            "rogue_5_copper_F_30_a" | "rogue_5_copper_R_15_a" | "rogue_5_copper_E_06_a" => (12, 4),
            _ => match rarity {
                2 => (4, 2),
                3 => (8, 3),
                4 => (12, 4),
                _ => return None,
            },
        };
        Some((id, if pay_hp { hp } else { gold }))
    }).collect::<Vec<_>>();
    if offers.is_empty() { return None; }
    let (id, cost) = offers[rng_below(&mut SeededRng::new(roll), offers.len())];
    Some((id.to_owned(), cost))
}

pub(super) fn battle_coins(
    pkg: &Package, detail: &Record<'_>, current: &Value, roll: u64, normal_only: bool, count: usize,
) -> Vec<String> {
    let mut eligible = coin_candidates(pkg, detail, current).into_iter()
        .filter_map(|(id, rarity)| (!normal_only || rarity == 2).then_some(id))
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(roll);
    (0..count.min(eligible.len()))
        .map(|_| {
            let index = rng_below(&mut rng, eligible.len());
            eligible.swap_remove(index).to_owned()
        })
        .collect()
}
