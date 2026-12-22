pub(in crate::rlv2) mod effects;
pub(in crate::rlv2) mod links;
use crate::rlv2::content::RogueTables;
use super::buffs::{ActiveEffects, EffectQuery, Phase, Stack, View};
use effects::Effect;
use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use dtnext_data::List;
use std::sync::Arc;
use super::{buff_unlocked, current_theme};

const THEME: &str = "rogue_6";

fn nodes<'a>(list: List<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(Some(list))
}

fn growth_cost(id: &str, node: &Record<'_>) -> Option<i64> {
    node.i64("TokenCost").filter(|cost| *cost > 0 && node.str("BuffId") == Some(id))
}

pub(super) fn theme_data<'a>(pkg: &'a Package, theme: &str) -> Option<Record<'a>> {
    let key = match theme {
        "rogue_1" => "Rl01",
        "rogue_2" => "Rl02",
        "rogue_3" => "Rl03",
        super::rogue_4_mechanics::THEME => "Rl04",
        "rogue_5" => "Rl05",
        THEME => "Rl06",
        _ => return None,
    };
    let data = pkg.rogue_root()?
        .table("CustomizeData")?.table(key)?;
    match theme {
        "rogue_1" | "rogue_2" | "rogue_3" => Some(data),
        _ => data.table("CommonDevelopment"),
    }
}

pub fn theme_developments<'a>(pkg: &'a Package, theme: &str) -> Option<List<'a>> {
    theme_data(pkg, theme)?.list("Developments")
}

pub(super) fn rogue_4_battle_runes(pkg: &Package, unlocked: Option<&Value>) -> Vec<Value> {
    paid_battle_runes(pkg, super::rogue_4_mechanics::THEME, unlocked, false)
}

fn open(pkg: &Package, theme: &str, node: &Record<'_>, now: i64) -> bool {
    let enroll = some_or!(node.nonempty_str("EnrollId"), return true);
    pkg.rogue_detail(theme)
        .and_then(|detail| detail.dict_record("Enrolls", enroll))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| now >= start)
}

pub(crate) fn remaining_growth_cost(pkg: &Package, theme: &str, unlocked: Option<&Value>, now: i64) -> i64 {
    theme_developments(pkg, theme)
        .into_iter()
        .flat_map(nodes)
        .filter(|(id, _)| !buff_unlocked(unlocked, id))
        .filter(|(_, node)| open(pkg, theme, node, now))
        .filter_map(|(id, node)| growth_cost(id, &node))
        .fold(0, i64::saturating_add)
}

fn front_reached(
    node: &Record<'_>,
    unlocked: &Value,
    root_allowed: bool,
    require_all: bool,
) -> bool {
    let front = some_or!(node.list("FrontNodeId").filter(|front| !front.is_empty()), return root_allowed);
    let reached = |i| {
        front
            .str(i)
            .is_some_and(|id| buff_unlocked(Some(unlocked), id))
    };
    if require_all {
        (0..front.len()).all(reached)
    } else {
        (0..front.len()).any(reached)
    }
}

pub(super) use effects::display_total as theme_display_total;

pub(crate) fn sample_efficiency(pkg: &Package, current: &Value, unlocked: Option<&Value>) -> i64 {
    100 + theme_display_total(pkg, THEME, unlocked, "display_grow_point")
        + effects::linked(pkg,THEME,unlocked,&current["game"],effects::Effect::GrowthPoints,None)
}

pub(in crate::rlv2) fn run_nodes(state: &mut PlayerState, theme: &str) -> Option<Value> {
    let path: &[&str] = match theme {
        "rogue_1" | "rogue_5" => &["rlv2", "run", "growth", theme],
        "rogue_2" => &["rlv2", "run", "caerulaDevelopment"],
        "rogue_3" => &["rlv2", "run", "samiCulture"],
        "rogue_4" => &["rlv2", "run", "sarkaz", "developments"],
        "rogue_6" => &["rlv2", "run", "lifeGame"],
        _ => return None,
    };
    crate::ext::ext_get(state, path).or_else(|| {
        let game = state.run_part("game")?;
        if game["theme"].as_str() != Some(theme)
            || theme == "rogue_4" && game["mode"] != "NORMAL"
            || theme == "rogue_1" && !matches!(game["mode"].as_str(), Some("NORMAL" | "EASY")) {
            return None;
        }
        state.get(&["rlv2", "outer", theme, "buff", "unlocked"])
    })
}

/// The committed first landing is the sole owner of these node rewards.
pub(in crate::rlv2) fn grant_node_growth(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    node: Option<&str>,
    now: i64,
) -> RuleResult {
    let Some(node) = node else { return Ok(()); };
    let Some(theme) = current["game"]["theme"].as_str().map(str::to_owned) else { return Ok(()); };
    let learned = run_nodes(state, &theme);
    let active = View::for_run(pkg, current).with_unlocked(learned.as_ref()).paid_growth(Phase::EnterNode);
    let mut player = current["player"].take();
    for row in active.rows("node_into_reward").filter(|row| row.label_value("node") == Some(node)) {
        if let Some((id, count)) = row.label_value("id").zip(row.num("count")) {
            super::RunRewards::new(pkg, &theme, detail, now).give(state, &mut player, current, id, count as i64)?;
        }
    }
    current["player"] = player;
    Ok(())
}

pub(super) fn run_unlocked(state: &mut PlayerState) -> Option<Value> {
    run_nodes(state, THEME)
}

pub(super) fn apply_initial(pkg: &Package, unlocked: Option<&Value>, player: &mut Value) {
    apply_paid_opening(pkg, THEME, unlocked, player, &[
        Effect::OpeningGold, Effect::OpeningShield, Effect::SquadCapacity,
    ]);
}

pub(crate) fn rogue_5_value(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    theme_display_total(pkg, "rogue_5", unlocked, key)
}

struct Rogue5Settlement;
fn rogue_5_settlement(pkg: &Package) -> Arc<RuleResult<Rogue5Settlement>> {
    pkg.cached_projection(|| {
        let checked = || -> Option<Rogue5Settlement> {
            let growth = theme_data(pkg,"rogue_5")?;
            let tiers = growth.list("DevelopmentsDifficultyNodeInfos").filter(|rows|!rows.is_empty())?;
            let mut seen = std::collections::BTreeSet::new();
            for (id,row) in nodes(tiers) {
                if row.str("BuffId") != Some(id) || !seen.insert(id)
                    || !effects::has_growth_tier(pkg,"rogue_5",id, effects::Effect::GrowthPoints) {
                    return None;
                }
            }
            (seen.len() == tiers.len()).then_some(Rogue5Settlement)
        };
        checked().or_bad_request("当前原包缺少可验证的界园样本增幅")
    })
}

pub(super) fn require_rogue_5_settlement(pkg: &Package) -> RuleResult {
    rogue_5_settlement(pkg).as_ref().as_ref().map(|_| ()).map_err(Clone::clone)
}

pub(crate) fn rogue_5_settlement_percent(pkg: &Package, unlocked: Option<&Value>, game: &Value) -> RuleResult<i64> {
    require_rogue_5_settlement(pkg)?;
    Ok(100 + rogue_5_value(pkg, unlocked, "display_grow_point")
        + effects::linked(pkg,"rogue_5",unlocked,game,effects::Effect::GrowthPoints,None))
}

pub(super) fn apply_rogue_5_initial(pkg: &Package, unlocked: Option<&Value>, game: &Value, player: &mut Value) {
    let shield = effects::linked(pkg,"rogue_5",unlocked,game,effects::Effect::OpeningShield,None);
    let hope = effects::linked(pkg,"rogue_5",unlocked,game,effects::Effect::OpeningHope,None);
    super::add_property_i64(player,"shield",shield);
    if let Some(detail) = pkg.rogue_detail("rogue_5") {
        if let Some(id) = super::economy::NativeResource::Hope.id(&detail) {
            super::apply_resource_gain(&mut player["property"], &detail, id, hope);
        }
    }
    apply_paid_opening(pkg, "rogue_5", unlocked, player, &[
        Effect::OpeningGold, Effect::SquadCapacity, Effect::OpeningHp,
    ]);
}

pub(super) fn rogue_5_battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = run_nodes(state, "rogue_5");
    paid_battle_runes(pkg, "rogue_5", unlocked.as_ref(), false)
}

pub(super) fn battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = run_unlocked(state);
    paid_battle_runes(pkg, THEME, unlocked.as_ref(), false)
}

pub(crate) fn rogue_1_efficiency(pkg: &Package, unlocked: Option<&Value>) -> i64 {
    100 + rogue_1_total(pkg, unlocked, "display_grow_point")
}

fn rogue_1_total(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    theme_display_total(pkg, "rogue_1", unlocked, key)
}

pub(super) fn apply_rogue_1_initial(pkg: &Package, unlocked: Option<&Value>, player: &mut Value) {
    apply_paid_opening(pkg, "rogue_1", unlocked, player, &[
        Effect::OpeningGold, Effect::SquadCapacity, Effect::OpeningHp,
    ]);
}

fn rogue_1_run_unlocked(state: &mut PlayerState) -> Option<Value> {
    let game = state.run_part("game")?;
    if game["theme"] != "rogue_1" || !matches!(game["mode"].as_str(), Some("NORMAL" | "EASY")) {
        return None;
    }
    run_nodes(state, "rogue_1")
}

pub(super) fn rogue_1_battle_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = rogue_1_run_unlocked(state);
    paid_battle_runes(pkg, "rogue_1", unlocked.as_ref(), true)
}

fn apply_paid_opening(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    player: &mut Value,
    ordered: &[Effect],
) {
    // These are player properties, not actual collectible ids. Apply only
    // the existing theme's explicit operations, in its existing order.
    for &effect in ordered {
        let count = effects::amount(pkg, theme, unlocked, effect, None);
        match effect {
            Effect::OpeningGold => super::add_property_i64(player, "gold", count),
            Effect::OpeningShield => super::add_property_i64(player, "shield", count),
            Effect::SquadCapacity => super::add_property_i64(player, "capacity", count),
            Effect::OpeningHp => {
                super::add_hp(player, "max", count);
                super::add_hp(player, "current", count);
            }
            _ => unreachable!("not a paid opening player property"),
        }
    }
}

fn paid_battle_runes(
    pkg: &Package,
    theme: &str,
    unlocked: Option<&Value>,
    temporary_life: bool,
) -> Vec<Value> {
    let active = View::new(theme).with_package(pkg).with_unlocked(unlocked).paid_growth(Phase::Battle);
    battle_growth_runes(&active, temporary_life)
}

/// These permanent stat rows have one combined client operation, rather than
/// an independent multiply for each learned node. Keep value encodings and order.
pub(in crate::rlv2) fn battle_growth_runes(
    active: &ActiveEffects,
    temporary_life: bool,
) -> Vec<Value> {
    let amount = |key, param| active.amount(EffectQuery::new(key, param, Stack::Sum)).unwrap_or_default();
    let chars = ["atk", "def", "max_hp"].into_iter()
        .map(|param| (param, (amount("char_attribute_mul", param) * 100.0).round() as i64))
        .filter(|&(_, percent)| percent > 0)
        .map(|(key, percent)| json!({"key":key,"value":percent as f64/100.0,"valueStr":null}))
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    if !chars.is_empty() {
        out.push(json!({"key":"char_attribute_mul","blackboard":chars}));
    }
    for key in ["level_char_limit_add", "level_life_point_add"] {
        if key == "level_life_point_add" && !temporary_life {
            continue;
        }
        let value = amount(key, "value").round() as i64;
        if value > 0 {
            out.push(json!({"key":key,"blackboard":[{"key":"value","value":value,"valueStr":null}]}));
        }
    }
    out
}

pub fn unlock_difficulty_links(list: List<'_>, unlocked: &mut Value) {
    // 难度节点接通不消费成长点，EnableGrade 控制当局生效。
    while let Some(id) = nodes(list)
        .filter(|(id, node)| {
            node.i64("NodeType") == Some(3) && id.contains("_difficulty_")
        })
        .find(|(id, node)| {
            !buff_unlocked(Some(unlocked), id) && front_reached(node, unlocked, false, false)
        })
        .map(|(id, _)| id)
    {
        unlocked[id] = json!(1);
    }
}

/// Give a fresh full template the authored growth budget and consume it via
/// the normal unlock operation. No exploration, clear, or reward is fabricated.
pub(super) fn seed_template_growth(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    now: i64,
) -> RuleResult {
    let Some(list) = theme_developments(pkg, theme) else { return Ok(()); };
    let path = ["rlv2", "outer", theme, "buff"];
    let Some(before) = state.get(&path).filter(Value::is_object) else { return Ok(()); };
    let mut ids: Vec<_> = nodes(list)
        .filter(|(_, node)| open(pkg, theme, node, now))
        .filter_map(|(id, node)| growth_cost(id, &node).map(|cost| (id, cost)))
        .collect();
    ids.sort_unstable();
    ids.dedup_by_key(|(id, _)| *id);

    let mut draft = state.fork();
    loop {
        let mut progressed = false;
        for &(id, cost) in &ids {
            let buff = draft.get(&path).unwrap_or_default();
            if buff_unlocked(buff.get("unlocked"), id) { continue; }
            let owned = buff["pointOwned"].i64_or_zero();
            let mut attempt = draft.fork();
            // Top up only the cost of this node. A gated node never consumes
            // or leaves a balance; already-owned points are not discarded.
            if owned < cost {
                attempt.set_i64(&["rlv2", "outer", theme, "buff", "pointOwned"], cost)?;
            }
            if unlock_buff(&mut attempt, pkg, theme, id, now)? {
                draft = attempt;
                progressed = true;
            }
        }
        if !progressed { break; }
    }
    if draft.get(&path).as_ref() != Some(&before) {
        *state = draft;
    }
    Ok(())
}

pub fn unlock_buff(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    buff_id: &str,
    now: i64,
) -> RuleResult<bool> {
    if !matches!(theme, "rogue_1" | "rogue_2" | "rogue_3" | super::rogue_4_mechanics::THEME | "rogue_5" | THEME) || current_theme(state).is_some() {
        return Ok(false);
    }
    let list = theme_developments(pkg, theme).or_internal("集成战略局外成长内容缺失")?;
    let (id, node) = some_or!(nodes(list).find(|(id, _)| *id == buff_id), return Ok(false));
    let cost = some_or!(growth_cost(id, &node).filter(|_| open(pkg, theme, &node, now)), return Ok(false));
    let path = ["rlv2", "outer", theme, "buff"];
    let mut buff = some_or!(state.get(&path).filter(Value::is_object), return Ok(false));
    let mut unlocked = buff
        .get("unlocked")
        .filter(|unlocked| unlocked.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let owned = buff.field_i64("pointOwned").unwrap_or(0);
    if buff_unlocked(Some(&unlocked), id) || owned < cost {
        return Ok(false);
    }
    unlock_difficulty_links(list, &mut unlocked);
    let require_all = pkg.rogue_detail(theme)
        .and_then(|detail| detail.table("DetailConst"))
        .and_then(|constants| constants.bool("NeedAllFrontNode"))
        .unwrap_or(false);
    if !front_reached(&node, &unlocked, true, require_all) {
        return Ok(false);
    }
    let total_cost = buff.field_i64("pointCost")
        .unwrap_or(0).checked_add(cost).or_internal("集成战略成长点累计消耗超出范围")?;
    unlocked[id] = json!(1);
    unlock_difficulty_links(list, &mut unlocked);
    buff["pointOwned"] = json!(owned - cost);
    buff["pointCost"] = json!(total_cost);
    buff["unlocked"] = unlocked.clone();
    state.set_value(&path, buff)?;
    if theme == "rogue_2" {
        super::rogue_2_progress::sync_upgraded_bands(state, pkg, &unlocked)?;
        if let Some(detail) = pkg.rogue_detail(theme) {
            let path = &["rlv2", "outer", theme];
            let mut outer = state.get(path).unwrap_or_default();
            super::rogue_2_archive::project(state, pkg, &detail, &mut outer, now);
            state.set_value(path, outer)?;
        }
    }
    if super::growth_bands::uses_authored_bands(theme) {
        if let Some(detail) = pkg.rogue_detail(theme) {
            super::growth_bands::sync_theme(state, pkg, theme, &detail, now)?;
        }
    }
    if matches!(theme, THEME | "rogue_3") {
        let rules = super::growth_bands::for_package(pkg);
        for band in rules.owned(theme, Some(&unlocked)) {
            let path = ["rlv2", "outer", theme, "collect", "band", band];
            if state.get_i64_or_zero(&["rlv2", "outer", theme, "collect", "band", band, "state"]) == 0 {
                state.set_value(&path, json!({"state":1,"progress":null}))?;
            }
        }
    }
    Ok(true)
}
