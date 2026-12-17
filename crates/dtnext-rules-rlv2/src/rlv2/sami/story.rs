//! 萨米主线分支由局内事件及实际首领关卡推进。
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
        _ if sami_modes::investigation(current).is_some() => None,
        5 | 6 if blackstream_mechanics::has_relic(current, FLUID) => Some(7),
        5 if blackstream_mechanics::has_relic(current, FLOWER) => Some(6),
        _ => None,
    }
}

pub(in crate::rlv2) fn expansion_open(detail: &Record<'_>, number: i64, now: i64) -> bool {
    scrap::row(detail, "Enrolls", &format!("rogue_3_enroll_{number}"))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| start <= now)
}

pub(in crate::rlv2) fn prepare_floor(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    map: &mut Value,
    truth: Option<&mut Value>,
    floor: i64,
    now: i64,
    floor_seed: u64,
) -> Result<(), RuleError> {
    let key = floor.to_string();
    let (Some(nodes), Some(truth)) = (map["zones"][&key]["nodes"].as_object_mut(), truth) else {
        return Ok(());
    };
    let last = nodes
        .values()
        .filter_map(exploration::node_pos_x)
        .max()
        .unwrap_or(0);
    let investigation = sami_modes::investigation(current);
    if investigation.is_some() && floor == 5 {
        if let (Some(stage), Some(index)) = (
            sami_modes::boss_stage(current, floor_seed),
            column(nodes, last, false),
        ) {
            set_node(nodes, truth, &index, 4, Some(stage));
        }
        return Ok(());
    }
    let mut rng = SeededRng::new(floor_seed);
    let grade = current["game"]["equivalentGrade"]
        .as_i64()
        .or_else(|| current["game"]["modeGrade"].as_i64())
        .unwrap_or(0);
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
            && grade >= 12
            && expansion_open(detail, 2, now)
            && rng_chance(&mut rng, 0.35);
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
        let additions = [(5, EV_SACRIFICE), (6, EV_PORTAL), (7, EV_EXPEDITION)];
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
                && (investigation.is_some() || sami_progress::unlocked(state, buff))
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
        && blackstream_mechanics::has_relic(current, ROAD)
        && !blackstream_mechanics::has_relic(current, FLOWER)
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "sami", "roadFloor"]) == Some(floor)
    {
        let battle_x = last - 3;
        if let (Some(before), Some(after)) = (
            column(nodes, battle_x, true),
            column(nodes, battle_x + 1, true),
        ) {
            let stage = truth["nodes"][&before]["stage"]
                .as_str()
                .map(str::to_owned)
                .filter(|id| id.starts_with("ro3_e_"))
                .or_else(|| {
                    let stages = detail.list("Stages")?;
                    (0..stages.len())
                        .filter_map(|i| stages.table(i)?.str("Key"))
                        .find(|id| id.starts_with(&format!("ro3_e_{floor}_")))
                        .map(str::to_owned)
                });
            if let Some(stage) = stage {
                set_node(nodes, truth, &before, 2, Some(&stage));
            }
            set_node(nodes, truth, &after, EV_STORY, None);
            let pos = nodes[&after]["pos"].clone();
            if let Some(next) = nodes
                .get_mut(&before)
                .and_then(|node| node["next"].as_array_mut())
            {
                next.retain(|edge| edge["x"].as_i64() != Some(battle_x));
                if !next
                    .iter()
                    .any(|edge| edge["x"] == pos["x"] && edge["y"] == pos["y"])
                {
                    next.push(pos);
                }
            }
            pin(state, &key, &after, "scene_ro3_story3_enter")?;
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
    let Some(node) = nodes.get_mut(index) else {
        return;
    };
    truth["nodes"][index] = json!({"type":ty});
    if let Some(stage) = stage {
        truth["nodes"][index]["stage"] = json!(stage);
    }
    if let Some(fields) = node.as_object_mut() {
        fields.remove("stage");
    }
    if node["visibility"].as_i64().unwrap_or(0) == 0 || ty == 4 {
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

fn pin(state: &mut PlayerState, zone: &str, node: &str, scene: &str) -> Result<(), RuleError> {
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
    now: i64,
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
    if sami_modes::investigation(current).is_none() && ty == 32
        && zone
            .parse::<i64>()
            .is_ok_and(|floor| (1..=6).contains(&floor))
        && blackstream_mechanics::has_relic(current, INVITATION)
        && !blackstream_mechanics::has_relic(current, FLUID)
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
        let mut rng = SeededRng::new(seed(now, THEME, &format!("sacrifice|{zone}|{node}")));
        return Some(scenes[rng_below(&mut rng, scenes.len())].into());
    }
    if ty == EV_PORTAL {
        let floor = zone.parse::<i64>().ok()?.clamp(2, 6);
        let options: Vec<_> = [
            "1a", "1b", "1c", "1d", "1e", "2a", "2b", "2c", "3a", "3b", "3c",
        ]
        .into_iter()
        .map(|layout| format!("scene_ro3_portal0{floor}0{layout}_enter"))
        .filter(|id| scrap::row(detail, "ChoiceScenes", id).is_some())
        .collect();
        if !options.is_empty() {
            let mut rng = SeededRng::new(seed(now, THEME, &format!("portal|{zone}|{node}")));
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

pub(in crate::rlv2) fn scene_options(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    if let Some((family, step)) = scene
        .strip_prefix("scene_ro3_portal")
        .and_then(|id| id.rsplit_once('_'))
    {
        let choice = |id| format!("choice_ro3_portal{family}_{id}");
        let options = match step {
            "enter" => std::iter::once(choice(1)).chain(
                PORTAL_CHOICES.into_iter().map(choice)
                    .filter(|id| portal_destination(detail, id).is_some()),
            ).collect::<Vec<_>>(),
            "1" => (3..=6).map(choice).collect(),
            _ => return None,
        };
        return Some(options.into_iter()
            .filter(|id| scrap::row(detail, "Choices", id).is_some())
            .collect());
    }
    let (stem, options): (&str, &[u8]) = match scene {
        "scene_ro3_story1_enter" => ("story1", &[1, 2]),
        "scene_ro3_story2_enter" => ("story2", &[1, 2]),
        "scene_ro3_story3_enter" => ("story3", &[1, 2]),
        "scene_ro3_ex1_enter" => ("ex1", &[1, 2]),
        "scene_ro3_ex1_1" => ("ex1", &[3]),
        "scene_ro3_ex2_enter" => ("ex2", &[1, 2, 3]),
        "scene_ro3_ex2_1" => ("ex2", &[4, 5, 6, 7]),
        "scene_ro3_ex2_2" => ("ex2", &[8, 9, 10, 11]),
        "scene_ro3_ex3_enter" => ("ex3", &[1]),
        "scene_ro3_ex3_1" => ("ex3", &[2]),
        "scene_ro3_ex3_2" => ("ex3", &[3]),
        "scene_ro3_ex3_3" => ("ex3", &[4]),
        "scene_ro3_ex3_4" => ("ex3", &[5]),
        "scene_ro3_ex3_5" => ("ex3", &[6]),
        "scene_ro3_scout_enter" => ("scout", &[1, 2, 3]),
        "scene_ro3_sacrifice1_enter" => ("sacrifice1", &[1, 5, 14]),
        "scene_ro3_sacrifice1a_enter" => ("sacrifice1a", &[1, 5, 14]),
        "scene_ro3_sacrifice2_enter" => ("sacrifice2", &[1, 5, 14]),
        _ if scene.starts_with("scene_ro3_story")
            || scene.starts_with("scene_ro3_ex")
            || scene.starts_with("scene_ro3_scout")
            || scene.starts_with("scene_ro3_sacrifice") =>
        {
            return Some(vec!["choice_leave".into()]);
        }
        _ => return None,
    };
    Some(
        options
            .iter()
            .map(|n| format!("choice_ro3_{stem}_{n}"))
            .collect(),
    )
}

pub(in crate::rlv2) fn choice_condition(current: &Value, choice: &str) -> Option<bool> {
    Some(match choice {
        "choice_ro3_story1_2" => blackstream_mechanics::has_relic(current, HELMET),
        "choice_ro3_ex1_1" => blackstream_mechanics::has_relic(current, INVITATION),
        "choice_ro3_ex2_3" | "choice_ro3_ex2_7" | "choice_ro3_ex2_11" => {
            blackstream_mechanics::has_relic(current, ANMA)
        }
        "choice_ro3_ex2_6" => blackstream_mechanics::has_relic(current, HELMET),
        "choice_ro3_ex2_10" => blackstream_mechanics::has_relic(current, FLOWER),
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
            let start = current["game"]["start"].as_i64().unwrap_or(0);
            let key = format!("portal|{family}|{}", current["player"]["cursor"]);
            let mut rng = SeededRng::new(seed(start, THEME, &key));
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
    let Some(choices) = scene["choices"].as_object_mut() else {
        return;
    };
    let investigation = sami_modes::investigation(current).is_some();
    if choices.contains_key("choice_ro3_scout_3")
        && (investigation || !super::super::sami_progress::has_clear(state, "ro3_ending_2")
            || blackstream_mechanics::has_relic(current, ROAD))
    {
        choices.remove("choice_ro3_scout_3");
    }
    if investigation || !super::super::sami_progress::has_clear(state, "ro3_ending_1") {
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

pub(in crate::rlv2) fn enter_portal(state: &mut PlayerState, current: &Value, player: &mut Value, zone: &str) {
    match portal_variation(current, zone) {
        Some("variation_shop") => sami_modes::grant_gold(state, player, 15),
        Some("variation_6") => {
            add_hp(player, "max", 3);
            add_hp(player, "current", 3);
        }
        _ => {}
    }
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
) -> Result<(), RuleError> {
    let slot = blackstream_relics::instances(current)
        .find(|(_, item)| item["id"].as_str() == Some(id))
        .map(|(slot, _)| slot.to_owned())
        .ok_or_else(|| RuleError::bad_request("缺少该收藏品"))?;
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
) -> Result<(bool, Vec<Value>), RuleError> {
    let mut pushes = Vec::new();
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0);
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
                .ok_or_else(|| RuleError::bad_request("当前层没有首领地图"))?;
            let nodes = current["map"]["zones"][&key]["nodes"]
                .as_object_mut()
                .ok_or_else(|| RuleError::bad_request("当前层没有首领地图"))?;
            for (index, stage) in truth["nodes"]
                .as_object()
                .into_iter()
                .flatten()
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
            pushes.extend(blackstream_story::notify_ending(player, "ro3_ending_2"));
            return Ok((true, pushes));
        }
        "choice_ro3_story3_1" => {
            pushes.extend(blackstream_story::notify_ending(player, "ro3_ending_3"))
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
    detail: &Record<'_>,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let mut player = current["player"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    if pending
        .first()
        .and_then(|event| event.pointer("/content/expedition/_choiceId"))
        .and_then(Value::as_str)
        != Some("choice_ro3_scout_1")
    {
        return Err(RuleError::bad_request("没有待处理的萨米派遣"));
    }
    let origin = pending[0]["content"]["expedition"]["_originEventIndex"]
        .as_str()
        .map(str::to_owned);
    pending.remove(0);
    if !leave {
        let inst = choice
            .filter(|id| current["troop"]["chars"].get(*id).is_some())
            .ok_or_else(|| RuleError::bad_request("请选择一名本局干员"))?;
        if current["troop"]["expedition"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("已有干员在外探索"));
        }
        let scene = pending
            .first_mut()
            .filter(|event| {
                event["index"].as_str() == origin.as_deref()
                    && event["content"]["scene"]["id"].as_str() == Some("scene_ro3_scout_enter")
            })
            .ok_or_else(|| RuleError::bad_request("缺少先行一步场景"))?;
        scene["content"]["scene"] = super::super::choice::pinned_scene_content(
            detail,
            &current,
            &current["player"],
            "scene_ro3_scout_3",
        );
        current["troop"]["expedition"] = json!([inst]);
        state.set_value(&["rlv2", "current", "troop", "expedition"], json!([inst]))?;
        run_counter_add(state, &["expeditions"], 1);
    }
    player["state"] = json!(if pending.is_empty() {
        "WAIT_MOVE"
    } else {
        "PENDING"
    });
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(in crate::rlv2) fn prepare_expedition_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: i64,
    now: i64,
) -> Result<(), RuleError> {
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
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    if grade >= 6 {
        let mut rng = SeededRng::new(seed(now, THEME, &format!("scout|{zone}|{inst}")));
        rewards.push(json!({"id":"rogue_3_gold","count":2+rng_below(&mut rng,4),"instId":inst}));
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

pub(in crate::rlv2) fn confirm_expedition_return(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    if current["troop"]["hasExpeditionReturn"].as_bool() != Some(true) {
        return Ok(());
    }
    let result = current["troop"]["expeditionReturn"].clone();
    let report = &result["char"][0];
    let inst = report["instId"]
        .as_str()
        .filter(|id| current["troop"]["chars"].get(*id).is_some())
        .ok_or_else(|| RuleError::bad_request("派遣归来缺少干员"))?;
    if report["isUpgrade"].as_bool() == Some(true) {
        let op = &current["troop"]["chars"][inst];
        if let Some(owned) = recruit::upgrade_source(state, pkg, op).filter(|ch| ch["evolvePhase"] == 2) {
            recruit::project_direct_upgrade(&owned, &mut current["troop"]["chars"][inst]);
            run_counter_add(state, &["upgradeChar"], 1);
        }
    }
    if let Some(rewards) = result["rewards"].as_array() {
        for reward in rewards {
            let count = reward["count"].as_i64().unwrap_or(0);
            match reward["id"].as_str() {
                Some("rogue_3_vision") => {
                    super::super::sami_chaos::change_vision(&mut current, pkg, count)
                }
                Some("rogue_3_gold") => sami_modes::grant_gold(state, &mut current["player"], count),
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
    exploration::refresh_cursor_fog(state, &mut current)?;
    for section in ["player", "troop", "module", "map"] {
        state.set_value(&["rlv2", "current", section], current[section].take())?;
    }
    Ok(())
}
