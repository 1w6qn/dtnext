use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::*;

const THEME: &str = "rogue_4";
const DUEL: i64 = 262_144;
const BABEL: &str = "rogue_4_relic_final_1";
const HORN: &str = "rogue_4_relic_final_2";
const TIME_AND_LIGHT: &str = "rogue_4_relic_final_4";
const PETAL: &str = "rogue_4_relic_final_5";
const KARMA: &str = "rogue_4_relic_final_6";
const PREMONITION: &str = "rogue_4_relic_final_7";
const KEY: &str = "rogue_4_relic_final_11";
const ROLLING_ANCESTOR: &str = "rogue_4_relic_explore_7";
const IDEA: &str = "rogue_4_fragment_I_1";
const BADGE: &str = "rogue_4_fragment_D_09";
const DESPAIR: &str = "rogue_4_fragment_D_20";
const REDEMPTION: &str = "rogue_4_fragment_D_21";
const CESSATION: &str = "rogue_4_fragment_D_22";
pub(in crate::rlv2) const TRAVEL_ZONE: &str = "zone_portal_travel_1";

fn ending_completed(state: &mut PlayerState, required: Option<&str>) -> bool {
    state
        .get(&["rlv2", "outer", THEME, "record", "endingCnt", "NORMAL"])
        .and_then(|counts| counts.as_object().cloned())
        .is_some_and(|counts| {
            counts.iter().any(|(id, count)| {
                id.starts_with("ro4_ending_")
                    && required.is_none_or(|required| required == id)
                    && count.i64_or_zero() > 0
            })
        })
}

fn fragment_count(current: &Value, id: &str) -> usize {
    current["module"]["fragment"]["fragments"].object_values()
        .filter(|item| item["id"].as_str() == Some(id) && item["used"].as_bool() != Some(true))
        .count()
}

fn holds_fragment(current: &Value, id: &str) -> bool {
    fragment_count(current, id) > 0
}

/// 这些场景由特定地图、结局条件或后续剧情指定，不能混入普通随机事件。
pub(in crate::rlv2) fn reserved_scene(id: &str) -> bool {
    let family = some_or!(id.strip_prefix("scene_ro4_").and_then(|id| id.strip_suffix("_enter")), return false);
    matches!(family, "normal8" | "spring")
        || ["fin", "end", "egg", "nportal", "eportal"].into_iter().any(|prefix| family.starts_with(prefix))
}

pub(in crate::rlv2) fn scene(
    state: &mut PlayerState,
    current: &Value,
    node: &Value,
    zone: i64,
    node_index: &str,
) -> Option<&'static str> {
    const BOUNDARY: [&str; 6] = [
        "scene_ro4_nportal1_enter",
        "scene_ro4_nportal2_enter",
        "scene_ro4_nportal3_enter",
        "scene_ro4_nportal4_enter",
        "scene_ro4_nportal5_enter",
        "scene_ro4_nportal6_enter",
    ];
    let kind = node["type"].as_i64()?;
    let zone_id = current["map"]["zones"][zone.to_string()]["id"].as_str();
    match zone_id {
        Some(super::super::rogue_4_rescue::TERMINAL_ZONE) => {
            return match node["pos"]["x"].as_i64()? {
                0 => Some("scene_ro4_egg1_enter"),
                1 => Some("scene_ro4_egg2_enter"),
                2 => Some("scene_ro4_egg3_enter"),
                3 => Some("scene_ro4_end3_enter"),
                _ => None,
            };
        }
        Some(id) if (id.starts_with("zone_portal_revival_") || id.starts_with("zone_portal_normal_"))
            && kind == 32 && node["zone_end"].as_bool() == Some(true) =>
        {
            return Some("scene_ro4_spring_enter");
        }
        _ => {}
    }
    if kind == DUEL {
        return match node["stage"].as_str() {
            Some("ro4_duel_2") => Some("scene_ro4_sala2_enter"),
            Some("ro4_duel_3") => Some("scene_ro4_sala3_enter"),
            _ => Some("scene_ro4_sala1_enter"),
        };
    }
    if matches!(kind, EV_STORY | EV_STORY_HIDDEN) {
        if zone == 2 && node["pos"]["x"].as_i64() == Some(0) {
            return Some("scene_ro4_fin1_enter");
        }
        if kind == EV_STORY && zone == 5 && node["pos"]["x"].as_i64() == Some(6) {
            return Some("scene_ro4_end1_enter");
        }
        return Some("scene_ro4_eportal1_enter");
    }
    if kind == EV_PORTAL {
        return BOUNDARY.get(usize::try_from(zone - 1).ok()?).copied();
    }
    if kind == EV_SACRIFICE {
        return Some("scene_ro4_sacrifice1_enter");
    }
    if kind != 32 {
        return None;
    }
    let roll = random::keyed(state, current, THEME, &format!("story|{zone}|{node_index}")) % 4;
    if roll != 0 {
        return None;
    }
    if zone == 4 {
        return Some("scene_ro4_normal8_enter");
    }
    if ending_completed(state, None) {
        for (fragment, scene) in [
            (CESSATION, "scene_ro4_fin6_enter"),
            (REDEMPTION, "scene_ro4_fin5_enter"),
            (DESPAIR, "scene_ro4_fin4_enter"),
        ] {
            if holds_fragment(current, fragment) {
                return Some(scene);
            }
        }
        if !has_relic(current, PREMONITION)
            && !has_relic(current, KEY)
            && !has_relic(current, "rogue_4_relic_final_8")
            && !has_relic(current, "rogue_4_relic_final_9")
            && !has_relic(current, "rogue_4_relic_final_10")
        {
            return Some("scene_ro4_fin3_enter");
        }
    }
    if has_relic(current, BABEL) && !has_relic(current, "rogue_4_relic_final_3") {
        return Some("scene_ro4_fin2_enter");
    }
    None
}

pub(in crate::rlv2) fn auction_result(choice: &str, scene_seed: i64, event: &str) -> Option<String> {
    let branches = match choice {
        "choice_ro4_ent3_2" => [2, 3],
        "choice_ro4_ent3_3" => [6, 10],
        _ => return None,
    };
    // 「价高者得」的两轮竞价各有加价和成交两种结果，未公开权重。
    let mut rng = SeededRng::new(seed(scene_seed, THEME, &format!("auction|{event}|{choice}")));
    Some(format!("scene_ro4_ent3_{}", branches[rng_below(&mut rng, 2)]))
}

pub(in crate::rlv2) fn scene_options(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_ro4_")?.rsplit_once('_')?;
    detail.dict_record("ChoiceScenes", scene)?;
    if let Some(options) = menus.get(scene) {
        return Some(options);
    }

    if matches!(family, "rec1" | "normal12") {
        let title = if family == "rec1" { "刀口舔血" } else { "表达欲" };
        if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some(title) {
            return None;
        }
        let count = if family == "rec1" { 4 } else { 3 };
        if step == "enter" {
            let offers: &[usize] = if family == "rec1" { &[1, 2, 3, 4] } else { &[2, 3] };
            let choices: Vec<_> = offers.iter().map(|index| format!("choice_ro4_{family}_{index}")).collect();
            let prefix = format!("scene_ro4_{family}_");
            return choices.iter().all(|choice| {
                detail.dict_record("Choices", choice)
                    .and_then(|row| row.nonempty_str("NextSceneId"))
                    .is_some_and(|id| id.starts_with(&prefix) && id != scene
                        && detail.dict_record("ChoiceScenes", id).and_then(|row| row.str("Title")) == Some(title))
            }).then_some(choices);
        }
        return step.parse::<usize>().ok().filter(|n| (1..=count).contains(n))
            .map(|_| vec!["choice_leave".into()]);
    }

    // The terminal encounter's eggs and epilogue each have a single native scene.
    // There is no intermediate scene to which a same-family terminal choice could belong.
    if step == "enter" && (family.strip_prefix("egg").is_some_and(|n| n.parse::<u8>().is_ok()) || family == "end3") {
        let prefix = format!("scene_ro4_{family}_");
        if dtnext_data::record::key_values(detail.list("ChoiceScenes"))
            .filter(|(id, _)| id.starts_with(&prefix)).count() != 1
        {
            return None;
        }
        let prefix = format!("choice_ro4_{family}_");
        let mut choices = dtnext_data::record::key_values(detail.list("Choices"))
            .filter(|(id, _)| id.starts_with(&prefix));
        let (id, choice) = choices.next()?;
        return (choices.next().is_none() && choice.nonempty_str("NextSceneId").is_none())
            .then(|| vec![id.to_owned()]);
    }

    // Keep the designed leave-only results distinct from a missing menu.
    let leave = match (family, step) {
        ("spring", "1") | ("scout", "1" | "2") | ("normal8", "2" | "3") => true,
        ("sacrifice1", "4" | "7" | "8" | "10" | "11" | "13" | "15" | "18") => true,
        ("rest1" | "rest2" | "rest3" | "rest4" | "rest5" | "rest6", part) => part != "enter",
        ("normal6" | "ent3" | "fin1" | "fin2" | "fin3" | "fin4" | "fin5" | "fin6"
            | "end1" | "end2" | "sala1" | "sala2" | "sala3", part) => part != "enter",
        (family, part) if family.starts_with("nportal") || family.starts_with("eportal") =>
            !matches!(part, "enter" | "1" | "2"),
        _ => false,
    };
    leave.then(|| vec!["choice_leave".into()])
}

fn trade_material(family: &str) -> Option<(&'static str, &'static str)> {
    match family {
        "choice_ro4_fin4" => Some((DESPAIR, "rogue_4_relic_final_8")),
        "choice_ro4_fin5" => Some((REDEMPTION, "rogue_4_relic_final_9")),
        "choice_ro4_fin6" => Some((CESSATION, "rogue_4_relic_final_10")),
        _ => None,
    }
}

fn key_trade(choice: &str) -> Option<(&'static str, &'static str)> {
    trade_material(choice.strip_suffix("_1").or_else(|| choice.strip_suffix("_4"))?)
}

fn random_trade_cost(choice: &str) -> Option<&'static str> {
    trade_material(choice.strip_suffix("_2")?).map(|(fragment, _)| fragment)
}

fn idea_cost(choice: &str) -> i64 {
    match choice
        .strip_prefix("choice_ro4_")
        .and_then(|choice| choice.split_once('_'))
    {
        Some(("chest2", "10")) => 3,
        Some(("normal8", "1")) => 2,
        Some((family, "1")) if family.starts_with("nportal") || family.starts_with("eportal") => 2,
        Some((family, "4")) if family.starts_with("sala") => 2,
        _ => 0,
    }
}

pub(in crate::rlv2) fn uses_idea(choice: &str) -> bool {
    idea_cost(choice) > 0
}

pub(super) fn trade_badge(choice: &str) -> bool {
    matches!(choice, "choice_ro4_rest4_11" | "choice_ro4_rest5_11" | "choice_ro4_rest6_11")
}

pub(in crate::rlv2) fn has_badge(current: &Value) -> bool {
    holds_fragment(current, BADGE)
}

pub(in crate::rlv2) fn show_choice(current: &Value, choice: &str) -> bool {
    if !choice.starts_with("choice_ro4_") {
        return true;
    }
    if trade_badge(choice) {
        return has_badge(current);
    }
    let babel = has_relic(current, BABEL);
    let rolling = has_relic(current, ROLLING_ANCESTOR);
    let karma = has_relic(current, KARMA);
    if uses_idea(choice) {
        return fragment_count(current, IDEA) >= idea_cost(choice) as usize
            && (!choice.starts_with("choice_ro4_sala") || has_relic(current, PETAL) && !karma);
    }
    if let Some(fragment) = random_trade_cost(choice) {
        return holds_fragment(current, fragment);
    }
    if let Some((fragment, _)) = key_trade(choice) {
        return holds_fragment(current, fragment) && (choice.ends_with("_4") == has_relic(current, KEY));
    }
    match choice {
        "choice_ro4_res1_3" | "choice_ro4_res2_2" | "choice_ro4_res3_2" | "choice_ro4_res5_2" => {
            has_relic(current, "rogue_4_relic_explore_2")
        }
        "choice_ro4_bat3_2" | "choice_ro4_bat4_2" => has_relic(current, "rogue_4_relic_explore_3"),
        "choice_ro4_end1_1" => babel && !rolling && !karma,
        "choice_ro4_end1_2" => !rolling && !karma,
        "choice_ro4_end1_3" => babel && rolling && !karma,
        "choice_ro4_end1_4" => rolling && !karma,
        "choice_ro4_end1_5" => babel && !rolling && karma,
        "choice_ro4_end1_6" => !rolling && karma,
        "choice_ro4_end1_7" => babel && rolling && karma,
        "choice_ro4_end1_8" => rolling && karma,
        "choice_ro4_sacrifice1_2" | "choice_ro4_sacrifice1_9" => {
            !has_relic(current, HORN) && !has_relic(current, PETAL)
        }
        "choice_ro4_sacrifice1_11" | "choice_ro4_sacrifice1_12" => {
            !has_relic(current, HORN) && !has_relic(current, PETAL)
        }
        _ => true,
    }
}

pub(in crate::rlv2) fn choice_condition(current: &Value, choice: &str) -> Option<bool> {
    (uses_idea(choice) || trade_badge(choice) || random_trade_cost(choice).is_some()
        || handles_reward(choice) || choice.starts_with("choice_ro4_end1_"))
        .then(|| show_choice(current, choice))
}

pub(in crate::rlv2) fn filter_options(state: &mut PlayerState, current: &Value, scene: &mut Value) {
    let id = scene["id"].str_or_empty();
    let crown_locked =
        id == "scene_ro4_fin1_enter" && !ending_completed(state, Some("ro4_ending_1"));
    let sacrifice_locked = id == "scene_ro4_sacrifice1_enter" && !ending_completed(state, None);
    let choices = some_or!(scene["choices"].as_object_mut(), return);
    choices.retain(|choice, _| {
        (!crown_locked || choice != "choice_ro4_fin1_1")
            && (!sacrifice_locked
                || !matches!(
                    choice.as_str(),
                    "choice_ro4_sacrifice1_2" | "choice_ro4_sacrifice1_11"
                ))
            && (uses_idea(choice) || show_choice(current, choice))
    });
    let shown: Vec<_> = choices.keys().cloned().collect();
    if let Some(additional) = scene["choiceAdditional"].as_object_mut() {
        additional.retain(|choice, _| shown.contains(choice));
    }
}

pub(in crate::rlv2) fn handles_reward(choice: &str) -> bool {
    key_trade(choice).is_some()
        || matches!(choice, "choice_ro4_ent3_2" | "choice_ro4_ent3_3" | "choice_ro4_ent3_8")
        || matches!(
            choice,
            "choice_ro4_fin1_1" | "choice_ro4_sacrifice1_9" | "choice_ro4_sacrifice1_12" | "choice_ro4_spring_1"
        )
}

fn set_destination(player: &mut Value, ending: &str) {
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(in crate::rlv2) fn apply_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let grant = RunRewards::new(pkg, THEME, detail, now);
    let cost = idea_cost(choice);
    if trade_badge(choice) {
        super::super::rogue_4_mechanics::consume_item(current, BADGE, 1)?;
    }
    if cost > 0 {
        super::super::rogue_4_mechanics::consume_item(current, IDEA, cost)?;
    }
    if let Some(fragment) = random_trade_cost(choice) {
        // 随机收藏品由场景通用奖励逻辑发放，不改变钥匙持有状态与目标结局。
        super::super::rogue_4_mechanics::consume_item(current, fragment, 1)?;
    } else if let Some((fragment, relic)) = key_trade(choice) {
        super::super::rogue_4_mechanics::consume_item(current, fragment, 1)?;
        for id in [KEY, relic] {
            if !has_relic(current, id) {
                pushes.extend(grant.give(state, player, current, id, 1)?);
            }
        }
        set_destination(player, "ro4_ending_5");
    }
    match choice {
        "choice_ro4_spring_1" => {
            player["property"]["hp"]["current"] = player["property"]["hp"]["max"].clone();
        }
        "choice_ro4_normal8_3" if player["cursor"]["zone"].as_i64() != Some(4) => {
            return Err(RuleError::bad_request("变幻之城只可从或然歧域进入"));
        }
        "choice_ro4_fin1_1" => {
            RuleError::reject_if(!ending_completed(state, Some("ro4_ending_1")), "尚未完成憧憬未来")?;
            for id in ["rogue_4_fragment_D_01", "rogue_4_fragment_D_02"] {
                super::super::rogue_4_mechanics::add_fragment(state, pkg, current, id, now)?;
            }
        }
        "choice_ro4_sacrifice1_9" => pushes.extend(grant.give(state, player, current, HORN, 1)?),
        "choice_ro4_sacrifice1_12" => {
            player["property"]["gold"] = json!(0);
            pushes.extend(grant.give(state, player, current, PETAL, 1)?);
        }
        "choice_ro4_end2_1" if !has_relic(current, KEY) => set_destination(player, "ro4_ending_3"),
        choice if choice.starts_with("choice_ro4_end1_") => {
            let babel = matches!(
                choice,
                "choice_ro4_end1_1"
                    | "choice_ro4_end1_3"
                    | "choice_ro4_end1_5"
                    | "choice_ro4_end1_7"
            );
            let stage = fifth_floor_boss(current, babel);
            let nodes = current["map"]["zones"]["5"]["nodes"]
                .as_object_mut().or_internal("虚实疆界地图缺失")?;
            for node in nodes
                .values_mut()
                .filter(|node| node["type"].as_i64() == Some(4))
            {
                node["stage"] = json!(stage);
            }
            if let Some(ending) = stage_ending(current, 5, stage) {
                set_destination(player, ending);
            }
            return Ok(true);
        }
        _ => {}
    }
    Ok(false)
}

pub(in crate::rlv2) fn duel_stage(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro4_sala1_3" => Some("ro4_duel_1"),
        "choice_ro4_sala2_3" => Some("ro4_duel_2"),
        "choice_ro4_sala3_3" => Some("ro4_duel_3"),
        "choice_ro4_sala1_5" | "choice_ro4_sala2_5" | "choice_ro4_sala3_5" => Some("ro4_duel_b"),
        _ => None,
    }
}

pub(in crate::rlv2) fn forced_reroll(current: &Value, zone_key: &str) -> Option<i64> {
    let zone = zone_key
        .strip_prefix("zone_")
        .unwrap_or(zone_key)
        .parse::<i64>()
        .ok()?;
    ((1..=5).contains(&zone) && has_relic(current, HORN) && !has_relic(current, TIME_AND_LIGHT))
        .then_some(EV_STORY_HIDDEN)
}

fn fifth_floor_boss(current: &Value, babel: bool) -> &'static str {
    match (babel, has_relic(current, ROLLING_ANCESTOR), has_relic(current, KARMA)) {
        (false, false, false) => "ro4_b_4",
        (false, true, false) => "ro4_b_4_b",
        (false, false, true) => "ro4_b_4_c",
        (false, true, true) => "ro4_b_4_d",
        (true, false, false) => "ro4_b_5",
        (true, true, false) => "ro4_b_5_b",
        (true, false, true) => "ro4_b_5_c",
        (true, true, true) => "ro4_b_5_d",
    }
}

pub(in crate::rlv2) fn configure_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
    map: &mut Value,
) {
    configure_nodes(state, pkg, current, zone, &mut map["zones"][zone.to_string()]);
}

fn configure_nodes(state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, map_zone: &mut Value) {
    let unlocked = crate::rlv2::development::run_nodes(state, THEME);
    let present = |effect| native_growth::amount(pkg, THEME, unlocked.as_ref(), effect, None) > 0;
    let (sacrifice, portal, expedition) = (present(Growth::Sacrifice),present(Growth::Portal),present(Growth::Expedition));
    let nodes = some_or!(map_zone.get_mut("nodes").and_then(Value::as_object_mut), return);
    for node in nodes.values_mut() {
        match node["type"].as_i64() {
            Some(4) if zone == 5 => node["stage"] = json!(fifth_floor_boss(current, false)),
            Some(EV_SACRIFICE) if !sacrifice => {
                node["type"] = json!(32)
            }
            Some(EV_PORTAL) if !portal => {
                node["type"] = json!(32)
            }
            Some(EV_EXPEDITION) if !expedition => {
                node["type"] = json!(32)
            }
            _ => {}
        }
        if !matches!(
            node["type"].as_i64(),
            Some(4 | EV_PORTAL | EV_STORY | EV_STORY_HIDDEN | 131_072)
        ) {
            node["refresh"] = json!({"usedCount":0,"count":1,"cost":1});
        }
    }
}

pub(in crate::rlv2) fn is_travel(current: &Value, zone: i64) -> bool {
    current["map"]["zones"][zone.to_string()]["id"].as_str() == Some(TRAVEL_ZONE)
}

pub(in crate::rlv2) fn stage_pool_floor(current: &Value, zone: i64) -> i64 {
    let id = current["map"]["zones"][zone.to_string()]["id"].str_or_empty();
    if matches!(id, TRAVEL_ZONE | "zone_portal_end_1" | "zone_portal_end_2") {
        return 4;
    }
    id.strip_prefix("zone_")
        .and_then(|id| id.rsplit('_').next())
        .and_then(|floor| floor.parse().ok())
        .unwrap_or(zone)
}

pub(in crate::rlv2) fn enter_travel(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: i64,
) -> RuleResult<Vec<Value>> {
    let key = zone.to_string();
    let mut map_zone = current["map"]["zones"][&key].take();
    configure_nodes(state, pkg, current, 4, &mut map_zone);
    current["map"]["zones"][key] = map_zone;
    super::super::rogue_4_era::enter_paradox(state, pkg, current, zone)
}

pub(in crate::rlv2) fn next_floor(current: &Value, zone: i64) -> i64 {
    if is_travel(current, zone) {
        return 5;
    }
    match zone {
        5 if has_relic(current, KARMA) => 7,
        5 if has_relic(current, TIME_AND_LIGHT) => 6,
        5..=7 if has_relic(current, KEY) => 8,
        _ => zone + 1,
    }
}

pub(in crate::rlv2) fn stage_ending(current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    match (zone, stage) {
        (5, _) if has_relic(current, TIME_AND_LIGHT) || has_relic(current, KARMA) || has_relic(current, KEY) => None,
        (5, "ro4_b_4" | "ro4_b_4_b" | "ro4_b_4_c" | "ro4_b_4_d") => Some("ro4_ending_1"),
        (5, "ro4_b_5" | "ro4_b_5_b" | "ro4_b_5_c" | "ro4_b_5_d") => Some("ro4_ending_2"),
        (6..=7, _) if has_relic(current, KEY) => None,
        (6, "ro4_b_6") => Some("ro4_ending_3"),
        (7, "ro4_b_7") => Some("ro4_ending_4"),
        (8, "ro4_b_8") => Some("ro4_ending_5"),
        _ => None,
    }
}

pub(in crate::rlv2) fn battle_story(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    detail: &Record<'_>,
    player: &mut Value,
    stage: &str,
    outcome: &super::super::battle::BattleOutcome,
    now: i64,
) -> RuleResult<Vec<Value>> {
    if stage == "ro4_duel_b"
        && outcome
            .enemy_kills
            .get("enemy_2090_skzjbc")
            .copied()
            .unwrap_or(0)
            >= 2
        && !has_relic(current, KARMA)
    {
        return RunRewards::new(pkg, THEME, detail, now).give(state, player, current, KARMA, 1);
    }
    if has_relic(current, PREMONITION)
        && outcome
            .enemy_kills
            .get("enemy_2093_skzams")
            .copied()
            .unwrap_or(0)
            > 0
    {
        if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
            relics.retain(|_, item| item["id"].as_str() != Some(PREMONITION));
        }
        super::super::rogue_4_mechanics::add_fragment(state, pkg, current, DESPAIR, now)?;
        super::super::rogue_4_mechanics::refresh_fragment_weights(pkg, current)?;
    }
    Ok(Vec::new())
}
