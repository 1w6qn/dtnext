use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::*;

pub(in crate::rlv2) const THEME: &str = "rogue_3";
const HELMET: &str = "rogue_3_relic_boss_1";
const ROAD: &str = "rogue_3_relic_boss_2b";
const FLOWER: &str = "rogue_3_relic_boss_2";
const INVITATION: &str = "rogue_3_relic_boss_4a";
pub(in crate::rlv2) const FLUID: &str = "rogue_3_relic_boss_4b";
const ANMA: &str = "rogue_3_relic_explore_6";

pub(crate) fn stage_ending(stage: &str, zone: i64, current: &Value) -> Option<&'static str> {
    match (zone, stage) {
        (5, "ro3_b_4" | "ro3_b_5" | "ro3_b_6")
            if current["game"]["mode"].as_str() == Some("CHALLENGE") =>
        {
            Some("ro3_ending_c")
        }
        (5, "ro3_b_4" | "ro3_b_4_b") => Some("ro3_ending_1"),
        (5, "ro3_b_5" | "ro3_b_5_b") => Some("ro3_ending_2"),
        (6, "ro3_b_6" | "ro3_b_6_b") => Some("ro3_ending_3"),
        (7, "ro3_b_7" | "ro3_b_7_b") => Some("ro3_ending_4"),
        _ => None,
    }
}

pub(in crate::rlv2) fn next_floor(current: &Value, floor: i64) -> Option<i64> {
    match floor {
        1..=4 => Some(floor + 1),
        _ if rogue_3_modes::investigation(current).is_some() => None,
        5 | 6 if has_relic(current, FLUID) => Some(7),
        5 if has_relic(current, FLOWER) => Some(6),
        _ => None,
    }
}

pub(in crate::rlv2) fn expansion_open(detail: &Record<'_>, number: i64, now: i64) -> bool {
    detail.dict_record("Enrolls", &format!("rogue_3_enroll_{number}"))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| start <= now)
}

pub(in crate::rlv2) fn prepare_floor(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    map: &mut Value,
    truth: Option<&mut Value>,
    floor: i64,
    now: i64,
    floor_seed: u64,
) -> RuleResult {
    let key = floor.to_string();
    let (Some(nodes), Some(truth)) = (map["zones"][&key]["nodes"].as_object_mut(), truth) else {
        return Ok(());
    };
    let last = nodes
        .values()
        .filter_map(exploration::node_pos_x)
        .max()
        .unwrap_or(0);
    let investigation = rogue_3_modes::investigation(current);
    if investigation.is_some() && floor == 5 {
        if let (Some(stage), Some(index)) = (
            rogue_3_modes::boss_stage(current, floor_seed),
            column(nodes, last, false),
        ) {
            set_node(nodes, truth, &index, 4, Some(stage));
        }
        return Ok(());
    }
    let mut rng = SeededRng::new(floor_seed);
    let difficulty = difficulty_effects::current(pkg, current);
    let chance = crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current).amount("map","rogue_3.alternateBossChance");
    let boss = match floor {
        3 if !matches!(investigation, Some(6 | 13)) => {
            let count = if expansion_open(detail, 1, now) { 3 } else { 2 };
            Some(1 + rng_below(&mut rng, count) as i64)
        }
        5..=7 => Some(floor - i64::from(floor == 5)),
        _ => None,
    };
    if let Some(boss) = boss {
        let alternate = floor >= 5
            && difficulty.alternate_boss_since().is_some_and(|start|now>=start)
            && chance.is_some_and(|rate|rng_chance(&mut rng,rate));
        let stage = format!("ro3_b_{boss}{}", if alternate { "_b" } else { "" });
        if let Some(index) = column(nodes, last, false) {
            set_node(nodes, truth, &index, 4, Some(&stage));
        }
    }
    // 固定路线、交替列和奇偶层已限定节点，保留其他调查的特殊节点补位。
    if matches!(investigation, Some(4 | 6 | 7 | 12 | 13)) {
        return Ok(());
    }
    if (2..=5).contains(&floor) {
        let additions = [(Growth::Sacrifice, EV_SACRIFICE), (Growth::Portal, EV_PORTAL), (Growth::Expedition, EV_EXPEDITION)];
        let mut candidates: Vec<_> = nodes
            .iter()
            .filter(|(index, node)| {
                exploration::node_pos_x(node).is_some_and(|x| x > 0 && x < last - 1)
                    && truth["nodes"][*index]["type"]
                        .as_i64()
                        .is_some_and(|ty| ty & 7 == 0)
            })
            .map(|(index, _)| index.clone())
            .collect();
        for (buff, ty) in additions {
            if !candidates.is_empty()
                && (investigation.is_some() || native_growth::run(state, pkg, THEME, buff) > 0)
            {
                let pick = rng_below(&mut rng, candidates.len());
                let index = candidates.swap_remove(pick);
                set_node(nodes, truth, &index, ty, None);
            }
        }
    }
    if floor == 5 {
        for index in nodes
            .iter()
            .filter(|(_, node)| exploration::node_pos_x(node) == Some(last - 1))
            .map(|(index, _)| index.clone())
            .collect::<Vec<_>>()
        {
            set_node(nodes, truth, &index, EV_STORY, None);
            pin(state, &key, &index, "scene_ro3_story1_enter")?;
        }
    }
    if (3..=6).contains(&floor)
        && !has_relic(current, FLOWER)
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "sami", "roadFloor"]) == Some(floor)
    {
        if let Some(limit) = authored_road_limit(pkg, detail, current) {
            bind_ending_road(state, detail, nodes, truth, floor, last, limit)?;
        }
    }
    if floor == 7 {
        for (x, scene) in [(1, "scene_ro3_ex2_enter"), (3, "scene_ro3_ex3_enter")] {
            if let Some(index) = column(nodes, x, false) {
                set_node(nodes, truth, &index, EV_STORY, None);
                pin(state, &key, &index, scene)?;
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn active_road_buffs(pkg: &Package, current: &Value) -> Option<Vec<RelicBuff>> {
    if !current["inventory"]["relic"].object_values().any(|item| {
        item["id"].as_str() == Some(ROAD) && item["used"].as_bool() != Some(true)
    }) {
        return None;
    }
    super::super::content::run_relic_buffs(pkg, current, THEME, ROAD)
}

fn authored_road_limit(pkg: &Package, detail: &Record<'_>, current: &Value) -> Option<usize> {
    // Only the authored scout award and the active relic authorize this path.
    let award = detail.dict_record("Choices", "choice_ro3_scout_3")?
        .table("DisplayData")?.nonempty_str("ItemId")?;
    if award != ROAD {
        return None;
    }
    let buffs = active_road_buffs(pkg, current)?;
    let mut rows = buffs.iter().filter(|buff| buff.key == "force_path_gen"
        && buff.label_value("type") == Some("R3_ENDING_3"));
    let row = rows.next()?;
    let limit = row.num("max_in_layer")?;
    // A positive weight enables the authored mechanism; it is not a percentage
    // and the cap is not a request to generate that many paths.
    (rows.next().is_none() && row.num("weight").is_some_and(|n| n.is_finite() && n > 0.0)
        && limit.is_finite() && limit.fract() == 0.0 && (1.0..=f64::from(i32::MAX)).contains(&limit))
        .then_some(limit as usize)
}

fn bind_ending_road(
    state: &mut PlayerState, detail: &Record<'_>, nodes: &mut Map<String, Value>,
    truth: &mut Value, floor: i64, last: i64, limit: usize,
) -> RuleResult {
    const SCENE: &str = "scene_ro3_story3_enter";
    let zone = floor.to_string();
    let pins = crate::ext::ext_get(state, &["rlv2", "run", "sami", "scenes", &zone]);
    let placed = pins.as_ref().and_then(Value::as_object)
        .map_or(0, |entries| entries.values().filter(|value| value.as_str() == Some(SCENE)).count());
    if placed >= limit || detail.dict_record("ChoiceScenes", SCENE).is_none() {
        return Ok(());
    }

    // Keep the established single placement and no new draws. Never force an
    // orphaned story if the known layout lacks a battle, next edge list or node.
    let battle_x = last - 3;
    let (Some(before), Some(after)) = (column(nodes, battle_x, true), column(nodes, battle_x + 1, true))
        else { return Ok(()) };
    let pos = nodes[&after]["pos"].clone();
    if map::NodeCoord::parse(&pos).is_none() || nodes[&before]["next"].as_array().is_none()
        || pins.as_ref().and_then(|entries| entries.get(&after)).is_some()
    {
        return Ok(());
    }
    let elites = map::stage_pool(detail, &format!("ro3_e_{floor}_"));
    let stage = truth["nodes"][&before]["stage"].as_str()
        .and_then(|id| elites.iter().find(|candidate| candidate.as_str() == id))
        .or_else(|| elites.first());
    let Some(stage) = stage else { return Ok(()) };

    set_node(nodes, truth, &before, 2, Some(stage));
    set_node(nodes, truth, &after, EV_STORY, None);
    if let Some(next) = nodes.get_mut(&before).and_then(|node| node["next"].as_array_mut()) {
        next.retain(|edge| edge["x"].as_i64() != Some(battle_x));
        if !next.iter().any(|edge| edge["x"] == pos["x"] && edge["y"] == pos["y"]) {
            next.push(pos);
        }
    }
    pin(state, &zone, &after, SCENE)
}

fn column(nodes: &Map<String, Value>, x: i64, bottom: bool) -> Option<String> {
    let mut column: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| exploration::node_pos_x(node) == Some(x))
        .filter_map(|(index, node)| Some((node["pos"]["y"].as_i64()?, index)))
        .collect();
    column.sort_unstable_by_key(|(y, _)| *y);
    if bottom {
        column.last()
    } else {
        column.first()
    }
    .map(|(_, index)| (*index).clone())
}

fn set_node(
    nodes: &mut Map<String, Value>,
    truth: &mut Value,
    index: &str,
    ty: i64,
    stage: Option<&str>,
) {
    let node = some_or!(nodes.get_mut(index), return);
    truth["nodes"][index] = json!({"type":ty});
    if let Some(stage) = stage {
        truth["nodes"][index]["stage"] = json!(stage);
    }
    if let Some(fields) = node.as_object_mut() {
        fields.remove("stage");
    }
    if node["visibility"].i64_or_zero() == 0 || ty == 4 {
        node["type"] = json!(ty);
        node["visibility"] = json!(0);
        if let Some(stage) = stage {
            node["stage"] = json!(stage);
        }
    } else {
        node["type"] = json!(256);
        node["visibility"] = json!(if ty & 7 == 0 { 1 } else { 2 });
    }
}

fn pin(state: &mut PlayerState, zone: &str, node: &str, scene: &str) -> RuleResult {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "sami", "scenes", zone, node],
        json!(scene),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn scene(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    zone: &str,
    node: &str,
    target: &Value,
    ty: i64,
) -> Option<String> {
    if target["attach"]
        .as_array()
        .is_some_and(|effects| effects.iter().any(|id| id == "node_effect_boss"))
    {
        return Some("scene_ro3_story2_enter".into());
    }
    if let Some(scene) = crate::ext::ext_get(state, &["rlv2", "run", "sami", "scenes", zone, node])
    {
        return scene.as_str().map(str::to_owned);
    }
    if rogue_3_modes::investigation(current).is_none() && ty == 32
        && zone
            .parse::<i64>()
            .is_ok_and(|floor| (1..=6).contains(&floor))
        && has_relic(current, INVITATION)
        && !has_relic(current, FLUID)
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "sami", "invitationUsed"]).is_none()
    {
        return Some("scene_ro3_ex1_enter".into());
    }
    if ty == EV_SACRIFICE {
        let scenes = [
            "scene_ro3_sacrifice1_enter",
            "scene_ro3_sacrifice1a_enter",
            "scene_ro3_sacrifice2_enter",
        ];
        let mut rng = SeededRng::new(random::keyed(state, current, "sami-sacrifice", &format!("{zone}|{node}")));
        return Some(scenes[rng_below(&mut rng, scenes.len())].into());
    }
    if ty == EV_PORTAL {
        let floor = zone.parse::<i64>().ok()?.clamp(2, 6);
        let options: Vec<_> = [
            "1a", "1b", "1c", "1d", "1e", "2a", "2b", "2c", "3a", "3b", "3c",
        ]
        .into_iter()
        .map(|layout| format!("scene_ro3_portal0{floor}0{layout}_enter"))
        .filter(|id| detail.dict_record("ChoiceScenes", id).is_some())
        .collect();
        if !options.is_empty() {
            let mut rng = SeededRng::new(random::keyed(state, current, "sami-portal", &format!("{zone}|{node}")));
            return Some(options[rng_below(&mut rng, options.len())].clone());
        }
    }
    (ty == EV_EXPEDITION).then(|| "scene_ro3_scout_enter".into())
}

// 抓包确认 2 → 1、7 → 2。8..11 按内容包同族环境的顺序推定为 3..6。
const PORTAL_CHOICES: [u8; 6] = [2, 7, 8, 9, 10, 11];

pub(in crate::rlv2) fn portal_destination(detail: &Record<'_>, choice: &str) -> Option<(String, i64)> {
    let (family, option) = choice.strip_prefix("choice_ro3_portal")?.rsplit_once('_')?;
    let option = option.parse::<u8>().ok()?;
    let variation = PORTAL_CHOICES.iter().position(|&id| id == option)? + 1;
    let zones = detail.table("GameConst")?.list("PortalZones")?;
    let target = if family == "sample" {
        let suffix = format!("_{variation}");
        (0..zones.len()).filter_map(|i| zones.str(i))
            .find(|id| id.starts_with("zone_s_") && id.ends_with(&suffix))?.to_owned()
    } else {
        let (floor, layout) = family.strip_prefix('0')?.split_once('0')?;
        format!("zone_s_{floor}_{layout}_{variation}")
    };
    let index = (0..zones.len()).find(|&i| zones.str(i) == Some(target.as_str()))?;
    Some((target, 8 + index as i64))
}

pub(in crate::rlv2) fn scene_options(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (stem, step) = scene.strip_prefix("scene_ro3_")?.rsplit_once('_')?;
    detail.dict_record("ChoiceScenes", scene)?;
    if stem.starts_with("portal") {
        if !matches!(step, "enter" | "1") {
            return None;
        }
        let family = format!("choice_ro3_{stem}_");
        let follow_up = format!("scene_ro3_{stem}_1");
        let follow_up_exists = detail.dict_record("ChoiceScenes", &follow_up).is_some();
        let mut options: Vec<_> = dtnext_data::record::key_values(detail.list("Choices"))
            .filter_map(|(id, choice)| {
                let order = id.strip_prefix(&family)?.parse::<u16>().ok()?;
                let next = choice.nonempty_str("NextSceneId");
                let pick = match step {
                    "enter" => {
                        let is_teleport = choice.table("DisplayData")
                            .is_some_and(|display| display.str("FuncIconId") == Some("teleport"));
                        if is_teleport {
                            next.is_none() && portal_destination(detail, id).is_some()
                        } else {
                            choice.str("Title") == Some("取出伐木斧")
                                && follow_up_exists && next == Some(follow_up.as_str())
                        }
                    }
                    _ => next.is_none() && choice.str("Title") == Some("离开"),
                };
                pick.then_some((order, id))
            }).collect();
        options.sort_unstable_by_key(|(order, _)| *order);
        return Some(options.into_iter().map(|(_, id)| id.to_owned()).collect());
    }
    menus.get(scene).or_else(|| {
        let rest_result = matches!(stem, "rest1" | "rest2" | "rest3" | "rest4")
            && matches!(step, "1" | "2" | "3" | "4" | "5" | "6");
        (rest_result || ["story", "ex", "scout", "sacrifice"].iter().any(|prefix| stem.starts_with(prefix)))
            .then(|| vec!["choice_leave".into()])
    })
}

pub(in crate::rlv2) fn choice_condition(current: &Value, choice: &str) -> Option<bool> {
    Some(match choice {
        "choice_ro3_story1_2" => has_relic(current, HELMET),
        "choice_ro3_ex1_1" => has_relic(current, INVITATION),
        "choice_ro3_ex2_3" | "choice_ro3_ex2_7" | "choice_ro3_ex2_11" => {
            has_relic(current, ANMA)
        }
        "choice_ro3_ex2_6" => has_relic(current, HELMET),
        "choice_ro3_ex2_10" => has_relic(current, FLOWER),
        "choice_ro3_scout_1" => {
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"]
                    .as_object()
                    .is_some_and(|chars| !chars.is_empty())
        }
        _ => return None,
    })
}

pub(in crate::rlv2) fn filter_scene(state: &mut PlayerState, current: &Value, scene: &mut Value) {
    if let Some(family) = scene["id"].as_str()
        .and_then(|id| id.strip_prefix("scene_ro3_portal"))
        .and_then(|id| id.strip_suffix("_enter"))
    {
        let candidates: Vec<_> = PORTAL_CHOICES.into_iter()
            .map(|id| format!("choice_ro3_portal{family}_{id}"))
            .filter(|id| scene["choices"].get(id).is_some())
            .collect();
        if candidates.len() > 1 {
            let key = format!("{family}|{}", current["player"]["cursor"]);
            let mut rng = SeededRng::new(random::keyed(state, current, "sami-portal-choice", &key));
            let selected = rng_below(&mut rng, candidates.len());
            for (index, id) in candidates.iter().enumerate() {
                if index != selected {
                    for field in ["choices", "choiceAdditional"] {
                        if let Some(map) = scene[field].as_object_mut() {
                            map.remove(id);
                        }
                    }
                }
            }
        }
    }
    let choices = some_or!(scene["choices"].as_object_mut(), return);
    let investigation = rogue_3_modes::investigation(current).is_some();
    if choices.contains_key("choice_ro3_scout_3")
        && (investigation || !super::super::rogue_3_progress::has_clear(state, "ro3_ending_2")
            || has_relic(current, ROAD))
    {
        choices.remove("choice_ro3_scout_3");
    }
    if investigation || !super::super::rogue_3_progress::has_clear(state, "ro3_ending_1") {
        for id in [
            "choice_ro3_sacrifice1_14",
            "choice_ro3_sacrifice1a_14",
            "choice_ro3_sacrifice2_14",
        ] {
            choices.remove(id);
        }
    }
}

pub(in crate::rlv2) fn portal_variation(current: &Value, zone: &str) -> Option<&'static str> {
    let region = current["map"]["zones"].get(zone)?;
    region["id"].as_str()?.strip_prefix("zone_s_")?;
    let values = region["variation"].as_array()?;
    [
        "variation_shop",
        "variation_shelter",
        "variation_1",
        "variation_2",
        "variation_3",
        "variation_4",
        "variation_5",
        "variation_6",
    ]
    .into_iter()
    .find(|id| values.iter().any(|value| value.as_str() == Some(id)))
}

pub(in crate::rlv2) fn enter_portal(
    state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>,
    current: &mut Value, player: &mut Value, zone: &str, new_map: bool, now: i64,
) -> RuleResult<Vec<Value>> {
    if new_map {
        match portal_variation(current, zone) {
            Some("variation_shop") => rogue_3_modes::grant_gold(state, player, 15),
            Some("variation_6") => {
                add_hp(player, "max", 3);
                add_hp(player, "current", 3);
            }
            _ => {}
        }
    }
    // Only a successful entry to an authored Sami hidden zone triggers this effect.
    let zone_id = current["map"]["zones"][zone]["id"].as_str().unwrap_or_default();
    if !dtnext_data::record::strings(detail.table("GameConst").and_then(|row| row.list("PortalZones")))
        .any(|id| id == zone_id)
    {
        return Ok(Vec::new());
    }
    prepare_expedition_return(state, pkg, current, zone)?;
    let mut pushes = Vec::new();
    for (_, buff) in super::super::content::slot_effects(pkg, current, THEME, &["secret_into_reward"]) {
        let Some(id) = buff.label_value("id") else { continue };
        let Some(count) = buff.num("count").filter(|count| {
            count.is_finite() && count.fract() == 0.0 && *count > 0.0 && *count <= f64::from(i32::MAX)
        }) else { continue };
        if super::super::content::roguelike_item_type(detail, id) == Some("CHAOS_PURIFY") {
            pushes.extend(RunRewards::new(pkg, THEME, detail, now).give(state, player, current, id, count as i64)?);
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn relic_cost(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro3_ex2_3" | "choice_ro3_ex2_7" | "choice_ro3_ex2_11" => Some(ANMA),
        "choice_ro3_ex2_6" => Some(HELMET),
        "choice_ro3_ex2_10" => Some(FLOWER),
        _ => None,
    }
}

pub(in crate::rlv2) fn consume_relic(
    state: &mut PlayerState,
    current: &mut Value,
    id: &str,
) -> RuleResult {
    let slot = rogue_6_relics::instances(current)
        .find(|(_, item)| item["id"].as_str() == Some(id))
        .map(|(slot, _)| slot.to_owned()).or_bad_request("缺少该收藏品")?;
    if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
        relics.remove(&slot);
    }
    state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
    Ok(())
}

pub(in crate::rlv2) fn choice_rewards(choice: &str) -> Option<Vec<(String, i64)>> {
    let rewards: &[(&str, i64)] = match choice {
        "choice_ro3_sacrifice1_14" | "choice_ro3_sacrifice1a_14" | "choice_ro3_sacrifice2_14" => {
            &[("rogue_3_totem_boss2_a", 1), ("rogue_3_totem_boss2_b", 1)]
        }
        "choice_ro3_ex3_3" => &[("rogue_3_upgrade_ticket_all", 2)],
        "choice_ro3_ex3_4" => &[("rogue_3_recruit_ticket_all", 1)],
        "choice_ro3_story1_2" => &[],
        _ => return None,
    };
    Some(
        rewards
            .iter()
            .map(|(id, count)| ((*id).into(), *count))
            .collect(),
    )
}

pub(in crate::rlv2) fn select(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
) -> RuleResult<(bool, Vec<Value>)> {
    let mut pushes = Vec::new();
    let zone = player["cursor"]["zone"].i64_or_zero();
    match choice {
        "choice_ro3_scout_3" => {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "sami", "roadFloor"], zone + 1)?;
        }
        "choice_ro3_ex1_3" => {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "sami", "invitationUsed"], 1)?;
        }
        "choice_ro3_story1_2" if zone == 5 => {
            let key = zone.to_string();
            let mut truth = crate::ext::ext_get(state, &["rlv2", "truth", &key])
                .or_bad_request("当前层没有首领地图")?;
            let nodes = current["map"]["zones"][&key]["nodes"]
                .as_object_mut().or_bad_request("当前层没有首领地图")?;
            for (index, stage) in truth["nodes"].object_entries()
                .filter_map(|(index, node)| match node["stage"].as_str() {
                    Some("ro3_b_4") => Some((index.clone(), "ro3_b_5")),
                    Some("ro3_b_4_b") => Some((index.clone(), "ro3_b_5_b")),
                    _ => None,
                })
                .collect::<Vec<_>>()
            {
                set_node(nodes, &mut truth, &index, 4, Some(stage));
            }
            crate::ext::ext_set(state, &["rlv2", "truth", &key], truth)?;
            pushes.extend(rogue_6_story::notify_ending(player, "ro3_ending_2"));
            return Ok((true, pushes));
        }
        "choice_ro3_story3_1" => {
            pushes.extend(rogue_6_story::notify_ending(player, "ro3_ending_3"))
        }
        _ => {}
    }
    Ok((false, pushes))
}

pub(in crate::rlv2) fn choice_stage(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro3_ex1_3" => Some("ro3_ev_8"),
        "choice_ro3_ex3_6" => Some("ro3_ev_9"),
        _ => None,
    }
}

pub(in crate::rlv2) fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult {
    let mut player = current["player"].take();
    let (mut pending, child) = crate::rlv2::runtime::pending::PendingQueue::dispatch(&mut player)?;
    RuleError::reject_if(child["content"]["expedition"]["_choiceId"] != "choice_ro3_scout_1", "没有待处理的萨米派遣")?;
    if !leave {
        let inst = choice
            .filter(|id| current["troop"]["chars"].get(*id).is_some())
            .or_bad_request("请选择一名本局干员")?;
        if current["troop"]["expedition"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("已有干员在外探索"));
        }
        let scene = pending.linked_scene(&child)?;
        RuleError::reject_if(scene["content"]["scene"]["id"] != "scene_ro3_scout_enter", "缺少先行一步场景")?;
        scene["content"]["scene"] = super::super::choice::pinned_scene_content_native(
            pkg,
            detail,
            &current,
            &player,
            "scene_ro3_scout_3",
        )?;
        current["troop"]["expedition"] = json!([inst]);
        state.set_value(&["rlv2", "current", "troop", "expedition"], json!([inst]))?;
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.resume(&mut player);
    state.save_part("player", player)?;
    Ok(())
}

pub(in crate::rlv2) fn prepare_expedition_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: &str,
) -> RuleResult {
    if current["troop"]["hasExpeditionReturn"].as_bool() == Some(true) {
        return Ok(());
    }
    let Some(inst) = current
        .pointer("/troop/expedition/0")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    let operator = &current["troop"]["chars"][&inst];
    let is_upgrade = operator["upgradeLimited"].as_bool() == Some(true)
        && recruit::upgrade_source(state, pkg, operator)
            .is_some_and(|op| op["evolvePhase"].as_i64() == Some(2));
    let mut rewards = vec![json!({"id":"rogue_3_vision","count":1,"instId":inst})];
    let learned = crate::rlv2::development::run_nodes(state, THEME);
    if let Some((low, high)) = crate::rlv2::development::effects::scout_gold(pkg, learned.as_ref(), &current["game"]) {
        let mut rng = SeededRng::new(random::keyed(state, current, "sami-scout", &format!("{zone}|{inst}")));
        let range=high.saturating_sub(low).saturating_add(1);
        rewards.push(json!({"id":"rogue_3_gold","count":low+rng_below(&mut rng,range as usize) as i64,"instId":inst}));
    }
    let result = json!({"char":[{"instId":inst,"isUpgrade":is_upgrade,"isCure":false,"isCandle":false}],"rewards":rewards});
    current["troop"]["expeditionReturn"] = result.clone();
    current["troop"]["hasExpeditionReturn"] = json!(true);
    state.set_value(&["rlv2", "current", "troop", "expeditionReturn"], result)?;
    state.set_value(
        &["rlv2", "current", "troop", "hasExpeditionReturn"],
        json!(true),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn confirm_expedition_return(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    let mut current = state.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
    if current["troop"]["hasExpeditionReturn"].as_bool() != Some(true) {
        return Ok(());
    }
    let result = current["troop"]["expeditionReturn"].clone();
    let report = &result["char"][0];
    let inst = report["instId"]
        .as_str()
        .filter(|id| current["troop"]["chars"].get(*id).is_some()).or_bad_request("派遣归来缺少干员")?;
    if report["isUpgrade"].as_bool() == Some(true) {
        let op = &current["troop"]["chars"][inst];
        if let Some(owned) = recruit::upgrade_source(state, pkg, op).filter(|ch| ch["evolvePhase"] == 2) {
            recruit::project_direct_upgrade(&owned, &mut current["troop"]["chars"][inst]);
            run_counter_add(state, &["upgradeChar"], 1);
        }
    }
    if let Some(rewards) = result["rewards"].as_array() {
        for reward in rewards {
            let count = reward["count"].i64_or_zero();
            match reward["id"].as_str() {
                Some("rogue_3_vision") => {
                    super::super::rogue_3_chaos::change_vision(&mut current, pkg, count)
                }
                Some("rogue_3_gold") => rogue_3_modes::grant_gold(state, &mut current["player"], count),
                _ => {}
            }
        }
    }
    if let Some(details) = current["troop"]["expeditionDetails"].as_object_mut() {
        details.remove(inst);
        state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails", inst])?;
    }
    current["troop"]["expedition"] = json!([]);
    current["troop"]["hasExpeditionReturn"] = json!(false);
    current["troop"]["expeditionReturn"] = Value::Null;
    exploration::refresh_cursor_fog(state, pkg, &mut current)?;
    for section in ["player", "troop", "module", "map"] {
        state.set_value(&["rlv2", "current", section], current[section].take())?;
    }
    Ok(())
}

pub(in crate::rlv2) mod exchange {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;
    use crate::rlv2::rogue_3::story::THEME;

    const EXCHANGE: &[&str] = &["rlv2", "run", "sami", "exchange"];
    const TOTEM_FAMILY: &str = "ro3_sacrifice2";

    pub(in crate::rlv2) fn grant_trade_hope(pkg: &Package, current: &Value, player: &mut Value, trigger: &str) {
        let id = "rogue_3_relic_explore_2";
        if !has_relic(current, id) {
            return;
        }
        let amount: i64 = relic_buffs(pkg, THEME, id).into_iter().flatten()
            .filter(|buff| buff.key == trigger && buff.text("id").as_deref() == Some("rogue_3_population"))
            .filter_map(|buff| buff.num("count"))
            .map(|count| count as i64)
            .sum();
        if amount > 0 {
            let max = &mut player["property"]["population"]["max"];
            *max = json!(max.as_i64().unwrap_or(0).saturating_add(amount));
        }
    }

    fn exchange_rarity(detail: &Record<'_>, instance: &Value, totem: bool) -> Option<i64> {
        if totem && (instance["used"] == true || !instance["index"].is_string()) {
            return None;
        }
        common::sacrifice_rarity(detail, instance["id"].as_str()?, if totem { 25 } else { 9 })
    }

    fn exchange_step<'a>(id: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
        let (family, step) = id.strip_prefix(prefix)?.rsplit_once('_')?;
        matches!(family, "ro3_sacrifice1" | "ro3_sacrifice1a" | TOTEM_FAMILY).then_some((family, step))
    }

    pub(in crate::rlv2) fn is_exchange(choice: &str) -> bool {
        matches!(exchange_step(choice, "choice_"), Some((_, "1")))
    }

    pub(in crate::rlv2) fn allowed(current: &Value, detail: &Record<'_>, choice: &str) -> bool {
        if choice == "choice_ro3_sacrifice2_1" {
            current["module"]["totem"]["totemPiece"]
                .as_array()
                .is_some_and(|pieces| pieces.iter().any(|piece| exchange_rarity(detail, piece, true).is_some()))
        } else {
            rogue_6_relics::instances(current)
                .any(|(_, item)| exchange_rarity(detail, item, false).is_some())
        }
    }

    pub(in crate::rlv2) fn enqueue(
        state: &mut PlayerState,
        origin: &Value,
        choice: &str,
    ) -> RuleResult<Value> {
        let family = choice
            .strip_prefix("choice_").and_then(|id| id.strip_suffix("_1")).or_internal("失与得选项缺少事件族")?;
        if origin["content"]["scene"]["id"].as_str() != Some(format!("scene_{family}_enter").as_str()) {
            return Err(RuleError::bad_request("失与得选项与当前场景不符"));
        }
        let event = common::sacrifice_event(state, family == TOTEM_FAMILY, None)?;
        crate::ext::ext_set(
            state,
            EXCHANGE,
            json!({"family":family,"index":event["index"],"origin":origin}),
        )?;
        Ok(event)
    }

    pub(in crate::rlv2) fn resolve(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        choice: Option<&str>,
        leave: bool,
    ) -> RuleResult<Vec<Value>> {
        let mut current = state.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
        let mut player = current["player"].take();
        let pending = player["pending"].as_array().or_bad_request("当前不在失与得")?;
        let mut exchange = crate::ext::ext_get(state, EXCHANGE)
            .filter(|exchange| {
                pending.first().is_some_and(|event| {
                    event["type"].as_str() == Some("SACRIFICE") && event["index"] == exchange["index"]
                })
            }).or_bad_request("当前没有待处理的交换")?;
        let mut scene = exchange["origin"].take();
        if !leave {
            let family = exchange["family"].as_str().or_internal("交换场景缺失")?;
            let detail = pkg.rogue_detail(THEME).or_internal("萨米主题缺失")?;
            let totem = family == TOTEM_FAMILY;
            let slot = choice.or_bad_request("请选择交换物品")?;
            let unavailable = || RuleError::bad_request("该物品无法交换");
            let rarity = if totem {
                let piece = current["module"]["totem"]["totemPiece"]
                    .as_array_mut()
                    .and_then(|pieces| pieces.iter_mut().find(|piece| piece["index"] == slot))
                    .ok_or_else(unavailable)?;
                let rarity = exchange_rarity(&detail, piece, true).ok_or_else(unavailable)?;
                piece["used"] = json!(true);
                state.set_value(
                    &["rlv2", "current", "module", "totem"],
                    &current["module"]["totem"],
                )?;
                rarity
            } else {
                let relics = current["inventory"]["relic"].as_object_mut().or_internal("收藏品库存缺失")?;
                let rarity = relics.get(slot).and_then(|item| exchange_rarity(&detail, item, false))
                    .ok_or_else(unavailable)?;
                relics.remove(slot);
                state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", slot])?;
                rarity
            };
            let scene_id = format!("scene_{family}_{}", rarity - 1);
            scene["content"]["scene"] =
                crate::rlv2::choice::pinned_scene_content_native(pkg, &detail, &current, &player, &scene_id)?;
            grant_trade_hope(pkg, &current, &mut player, "gift_on_sacrifice");
            run_counter_add(state, &["samiExchange"], 1);
            if totem {
                crate::rlv2::rogue_3_chaos::record_changes(state, pkg, &current, now)?;
            }
        }
        let mut pending = crate::rlv2::runtime::pending::PendingQueue::take(&mut player);
        pending.replace_at(0, scene);
        pending.install(&mut player);
        crate::ext::ext_remove(state, EXCHANGE)?;
        state.save_part("player", player)?;
        Ok(Vec::new())
    }

    pub(in crate::rlv2) fn scene_options(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
        exchange_step(scene, "scene_")?;
        detail.dict_record("ChoiceScenes", scene)?;
        menus.get(scene).or_else(|| Some(vec!["choice_leave".into()]))
    }

    fn gold_chance(detail: &Record<'_>, id: &str) -> Option<(f64, i64)> {
        let text = detail.dict_record("Choices", id)?.str("Description")?;
        let (percent, reward) = text.strip_prefix("有<@ro3.lose>")?
            .split_once("%</>概率获得<@ro3.get>")?;
        let percent = percent.parse::<u32>().ok().filter(|&p| p <= 100)?;
        let amount = reward.strip_suffix("</>源石锭")?.parse::<i64>().ok().filter(|&n| n > 0)?;
        Some((f64::from(percent) / 100.0, amount))
    }

    fn hp_pair(detail: &Record<'_>, id: &str) -> Option<(i64, i64)> {
        let copy = detail.dict_record("Choices", id)?.str("Description")?;
        let (left, right) = copy.strip_prefix("回复<@ro3.get>")?.strip_suffix("</>目标生命")?
            .split_once("</>或<@ro3.get>")?;
        let left = left.parse::<i64>().ok().filter(|&amount| amount > 0)?;
        let right = right.parse::<i64>().ok().filter(|&amount| amount > 0)?;
        Some((left, right))
    }

    pub(in crate::rlv2) fn choice_condition(
        detail: &Record<'_>, current: &Value, choice: &str,
    ) -> Option<bool> {
        let (family, step) = exchange_step(choice, "choice_")?;
        let level = current["module"]["chaos"]["level"].i64_or_zero();
        if matches!(step, "3" | "4" | "7" | "8" | "10" | "11") {
            let required = detail.dict_record("Choices", choice)
                .and_then(|row| row.nonempty_str("LockedCoverDesc"))
                .and_then(|text| text.strip_prefix("（需要<@ro3.lose>")?.strip_suffix("</>坍缩等级）"))
                .and_then(|text| text.parse::<i64>().ok()).filter(|&value| value >= 0);
            let authored_reward = if family == "ro3_sacrifice1a" {
                if matches!(step, "3" | "7" | "10") {
                    hp_pair(detail, choice).is_some()
                } else {
                    gold_chance(detail, choice).is_some()
                }
            } else {
                true
            };
            return Some(authored_reward && required.is_some_and(|required| level >= required));
        }
        match step {
            "12" => Some((5..=6).contains(&level)),
            "13" => Some(level >= 7),
            "14" => Some(
                !current["module"]["totem"]["totemPiece"]
                    .as_array()
                    .is_some_and(|pieces| {
                        pieces.iter().any(|piece| {
                            piece["used"].as_bool() != Some(true)
                                && matches!(
                                    piece["id"].as_str(),
                                    Some("rogue_3_totem_boss2_a" | "rogue_3_totem_boss2_b")
                                )
                        })
                    }),
            ),
            _ => None,
        }
    }

    pub(in crate::rlv2) fn reward(
        state: &mut PlayerState,
        detail: &Record<'_>,
        current: &Value,
        choice: &str,
        now: i64,
    ) -> Option<Vec<(String, i64)>> {
        let (family, step) = exchange_step(choice, "choice_")?;
        let key = format!("{choice}|{}", current["player"]["cursor"]);
        let mut rng = SeededRng::new(random::keyed(state, current, "sami-exchange", &key));
        if family == "ro3_sacrifice1a" {
            if matches!(step, "3" | "7" | "10") {
                let pair = hp_pair(detail, choice)?;
                // Same legacy local split and RNG; only the two quantities are
                // evidenced by the original copy.
                let amount = if rng_chance(&mut rng, 0.5) { pair.0 } else { pair.1 };
                return Some(vec![("rogue_3_hp".into(), amount)]);
            }
            if matches!(step, "4" | "8" | "11") {
                return Some(gold_chance(detail, choice)
                    .filter(|(chance, _)| rng_chance(&mut rng, *chance))
                    .map_or_else(Vec::new, |(_, count)| vec![("rogue_3_gold".into(), count)]));
            }
        }
        let rarity = match step {
            "2" => 2,
            "6" => 3,
            "9" => 4,
            _ => return None,
        };
        let mut ids = if family == TOTEM_FAMILY {
            item_pool(detail, THEME, "totem")
        } else {
            crate::rlv2::rogue_3_chaos::relic_pool(state, detail, current, now)
        };
        ids.retain(|id| {
            !id.contains("_boss")
                && !has_relic(current, id)
                && detail.dict_record("Items", id).is_some_and(|row| {
                    row.i64("Rarity") == Some(rarity) && row.bool("CanSacrifice") == Some(true)
                })
        });
        Some(if ids.is_empty() {
            Vec::new()
        } else {
            vec![(ids[rng_below(&mut rng, ids.len())].clone(), 1)]
        })
    }

    pub(in crate::rlv2) fn battle_stage(
        state: &mut PlayerState, detail: &Record<'_>, current: &Value, choice: &str, event: &str,
    ) -> Option<String> {
        let (_, step) = exchange_step(choice, "choice_")?;
        let floor = match step {
            "15" => 4,
            "16" => 5,
            _ => return None,
        };
        let prefix = format!("ro3_e_{floor}_");
        let pool: Vec<_> = detail.records("Stages")
            .filter_map(|row| row.str("Key"))
            .filter(|id| id.starts_with(&prefix))
            .collect();
        if pool.is_empty() {
            return None;
        }
        let mut rng = SeededRng::new(random::keyed(state, current, "sami-exchange-stage", &format!("{event}|{choice}")));
        Some(pool[rng_below(&mut rng, pool.len())].to_owned())
    }
}
