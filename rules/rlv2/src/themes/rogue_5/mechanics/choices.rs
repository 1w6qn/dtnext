use super::roster::can_dispatch;
use super::*;

pub(crate) fn record_ending(state: &mut PlayerState, brief: &Value) -> RuleResult {
    if let Some(ending) = brief["ending"].as_str().filter(|id| !id.is_empty()) {
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", ending], 1)?;
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", "any"], 1)?;
    }
    Ok(())
}

pub(crate) fn ended(state: &mut PlayerState, ending: &str) -> bool {
    if crate::ext::ext_get_i64(state, &["rlv2", "jiyuanEndings", ending]) == Some(1) {
        return true;
    }
    let matches = |id: &str| id.starts_with("ro5_ending_") && (ending == "any" || ending == id);
    if ExplorationCounts::has_normal_ending(state, THEME, matches) {
        return true;
    }
    // 较早的导入档可能只保留最近对局。
    let rows = state.get(&["rlv2", "outer", THEME, "record", "history"]);
    rows.as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|row| {
            let entry = row.get("brief").unwrap_or(row);
            let mode = entry.get("mode").or_else(|| row.get("mode"));
            let cleared = match entry.get("result") {
                Some(result) => mode.and_then(Value::as_str) == Some("NORMAL")
                    && result.as_i64() == Some(1),
                None => mode.is_none_or(|value| value == "NORMAL")
                    && entry["success"].as_i64() == Some(1),
            };
            cleared && entry["ending"].as_str().is_some_and(matches)
        })
}

pub(crate) fn candled(char: &Value) -> bool {
    char["charBuff"]
        .as_array()
        .is_some_and(|buffs| buffs.iter().any(|buff| buff.as_str() == Some(CANDLE)))
}

fn stash_available(current: &Value) -> bool {
    current["inventory"]["stashRecruit"].as_array()
        .is_some_and(|stash| !stash.is_empty())
}

pub(crate) fn show_choice(state: &mut PlayerState, pkg: &Package, current: &Value, choice: &str) -> bool {
    if !training_effects::choice_available(state, current, choice) {
        return false;
    }
    match choice {
        "choice_ro5_bat1_2" => choice_condition(current, &current["player"], choice) == Some(true),
        "choice_ro5_market_31" | "choice_ro5_market_32" => {
            !has_relic(current, INSTRUMENT) && ended(state, "any")
        }
        "choice_ro5_market_30" | "choice_ro5_market_37" => {
            has_relic(current, DOLL) && !has_relic(current, UNFORGIVEN)
        }
        "choice_ro5_camp1_6" | "choice_ro5_camp2_6" | "choice_ro5_camp1_7"
        | "choice_ro5_camp2_7" => has_relic(current, DOLL) && !has_relic(current, UNCEASING),
        "choice_ro5_end4_5" => has_relic(current, STELE),
        "choice_ro5_end4_6" => has_relic(current, SCROLL),
        "choice_ro5_end4_7" => has_relic(current, PAINT),
        "choice_ro5_end4_8" | "choice_ro5_end4_10" => has_relic(current, UNFORGIVEN) && has_relic(current, UNCEASING),
        _ if recall_choice(choice) => has_relic(current, INSTRUMENT) && !has_relic(current, DOLL),
        "choice_ro5_camp1_3" | "choice_ro5_camp2_3" => {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "jiyuanBorrowed"]).is_none()
                && current["troop"]["chars"].as_object()
                    .is_some_and(|chars| chars.values().any(|ch| !candled(ch)))
        }
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => native_growth::run(state, pkg, THEME, Growth::CampChoices) > 0,
        "choice_ro5_scout_1" | "choice_ro5_scout_3" => native_growth::run(state, pkg, THEME, Growth::Expedition) > 0,
        "choice_ro5_end1_1" | "choice_ro5_end1_2" => !has_relic(current, SCROLL),
        "choice_ro5_end1_3" | "choice_ro5_end1_4" => has_relic(current, SCROLL),
        "choice_ro5_scout_4" => has_relic(current, BOX) && !has_relic(current, PAINT) && !has_relic(current, SCROLL),
        "choice_ro5_scout_5" => has_relic(current, BOX) && has_relic(current, SCROLL),
        _ => true,
    }
}

pub(crate) fn borrow_candle(state: &mut PlayerState) -> RuleResult {
    let key = ["rlv2", "run", "jiyuanBorrowed"];
    RuleError::reject_if(crate::ext::ext_get_i64(state, &key).is_some(), "本次探索已借用司岁台库存")?;
    crate::ext::ext_set_i64(state, &key, 1).map(drop)
}

pub(crate) fn choice_condition(current: &Value, player: &Value, choice: &str) -> Option<bool> {
    if let Some((kind, cost)) = expedition_spec(choice) {
        return Some(
            (kind != "GUIDED" || (has_relic(current, BOX) && !has_relic(current, PAINT)))
                && (cost == 0 || player["property"]["hp"]["current"].i64_or_zero() > cost)
                && current["troop"]["chars"].as_object().is_some_and(|chars| {
                    chars.keys().any(|inst| can_dispatch(current, inst, kind))
                }),
        );
    }
    Some(match choice {
        "choice_ro5_bat1_2" => current["troop"]["chars"].as_object().is_some_and(|chars| chars.len() >= 4),
        "choice_ro5_bat5_2" => player["property"]["gold"].i64_or_zero() >= 20,
        "choice_ro5_end4_5" => has_relic(current, STELE),
        "choice_ro5_end4_6" => has_relic(current, SCROLL),
        "choice_ro5_end4_7" => has_relic(current, PAINT),
        "choice_ro5_end4_8" | "choice_ro5_end4_10" => has_relic(current, UNFORGIVEN) && has_relic(current, UNCEASING),
        _ if recall_choice(choice) => has_relic(current, INSTRUMENT) && !has_relic(current, DOLL),
        "choice_ro5_end1_1" => has_relic(current, STELE) && !has_relic(current, SCROLL),
        "choice_ro5_end1_2" => !has_relic(current, SCROLL),
        "choice_ro5_end1_3" => has_relic(current, STELE) && has_relic(current, SCROLL),
        "choice_ro5_end1_4" => has_relic(current, SCROLL),
        "choice_ro5_camp1_1"
        | "choice_ro5_camp2_1"
        | "choice_ro5_portal2_2"
        | "choice_ro5_portal3_2"
        | "choice_ro5_portal4_2"
        | "choice_ro5_portal5_2"
        | "choice_ro5_portal6_2"
        | "choice_ro5_portalboss_2" => stash_available(current),
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => {
            has_relic(current, BOARD) && !has_relic(current, SCROLL) && !has_relic(current, PAINT)
        }
        "choice_ro5_end2_1" => current["troop"]["chars"].as_object()
            .is_some_and(|chars| chars.values().any(candled)),
        "choice_ro5_scout_6" => {
            !has_relic(current, SCROLL)
                && current["troop"]["expeditionDetails"].as_object()
                    .is_some_and(|rows| rows.values().any(|v| v.as_i64() == Some(GUIDED)))
        }
        "choice_ro5_bosslokk_1" => current["troop"]["chars"].as_object()
            .is_some_and(|chars| chars.values().filter(|ch| candled(ch)).count() >= 5),
        "choice_ro5_bosslokk_3" => {
            player["property"]["hp"]["max"].i64_or_zero()
                >= 15
        }
        "choice_ro5_bosslokk_4" => {
            player["property"]["hp"]["current"].i64_or_zero()
                > 3
        }
        _ => return None,
    })
}

pub(crate) fn scene(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    node: &str,
    kind: i64,
) -> Option<&'static str> {
    let key = zone.to_string();
    let sky = current.pointer(&format!("/module/sky/zones/{key}"));
    let sky_kind = crate::portal::sky_node_kind(current, zone, node);
    match (zone, kind, sky_kind) {
        (5, EV_STORY, _) => Some("scene_ro5_end1_enter"),
        (6, EV_STORY, _) => Some("scene_ro5_end2_enter"),
        (7, EV_STORY, _) => Some("scene_ro5_end3_enter"),
        (8, EV_STORY, _) => Some("scene_ro5_end4_enter"),
        (1, EV_PORTAL, _) => Some("scene_ro5_portal1_enter"),
        (4, EV_PORTAL, _) if has_relic(current, BOX) => Some("scene_ro5_portalcopper_enter"),
        (4, EV_PORTAL, _) => Some("scene_ro5_portal3_enter"),
        (7, EV_PORTAL, _) => Some("scene_ro5_portalboss_enter"),
        (3, DUEL, _) => Some("scene_ro5_sala1_enter"),
        (_, DUEL, _) => Some("scene_ro5_sala2_enter"),
        (2, CAMP, _) if node.ends_with('0') => Some("scene_ro5_camp1_enter"),
        (_, CAMP, _) => Some("scene_ro5_camp2_enter"),
        (_, EV_EXPEDITION, _) => Some("scene_ro5_scout_enter"),
        (_, EV_WISH, _) => Some("scene_ro5_chest_enter"),
        (_, _, Some("TRIAL_GATE"))
            if sky.and_then(|data| data["id"].as_str()) == Some("zone_sky_1")
                && crate::portal::is_sky_ending_gate(state, zone, node)
                && !has_relic(current, BOARD)
                && ended(state, "ro5_ending_2") =>
        {
            Some("scene_ro5_bosslokk_enter")
        }
        (_, _, Some("INCIDENT_BOSS_ONLY"))
            if !has_relic(current, INK) && !has_relic(current, STELE) && ended(state, "ro5_ending_1") =>
        {
            Some("scene_ro5_heaven3_enter")
        }
        _ => None,
    }
}

pub(crate) fn choice_battle(choice: &str) -> bool {
    matches!(
        choice,
        "choice_ro5_camp1_2"
            | "choice_ro5_camp2_2"
            | "choice_ro5_camp1_5"
            | "choice_ro5_camp2_5"
            | "choice_ro5_sala1_2"
            | "choice_ro5_sala2_2"
            | "choice_ro5_sala1_5"
            | "choice_ro5_sala2_5"
    ) || recall_battle(choice)
}

fn recall_battle(choice: &str) -> bool {
    matches!(choice, "choice_ro5_portal1_6" | "choice_ro5_portal2_8" | "choice_ro5_portal3_8"
        | "choice_ro5_portal4_8" | "choice_ro5_portal5_8" | "choice_ro5_portalboss_6" | "choice_ro5_portalcopper_8")
}

fn recall_choice(choice: &str) -> bool {
    recall_battle(choice) || matches!(choice, "choice_ro5_portal1_5" | "choice_ro5_portal2_7"
        | "choice_ro5_portal3_7" | "choice_ro5_portal4_7" | "choice_ro5_portal5_7"
        | "choice_ro5_portalboss_5" | "choice_ro5_portalcopper_7")
}

pub(crate) fn ending_boss_choice(
    pkg: &Package,
    choice: &str,
    feature: &str,
) -> RuleResult<Option<(i64, String)>> {
    let selected = match choice {
        "choice_ro5_end1_1" => (5, "ro5_b_5".into()),
        "choice_ro5_end1_3" => (5, "ro5_b_5_b".into()),
        "choice_ro5_end4_2" => (8, "ro5_b_10".into()),
        "choice_ro5_end4_4" | "choice_ro5_end4_5" | "choice_ro5_end4_6" | "choice_ro5_end4_7"
        | "choice_ro5_end4_8" | "choice_ro5_end4_10" => {
            let stage = relic_buffs(pkg, THEME, feature)
                .into_iter()
                .flatten()
                .find(|buff| buff.key == "change_stage" && buff.text("from").as_deref() == Some("ro5_b_10"))
                .and_then(|buff| buff.text("to")).or_internal("来去处支线缺少关卡替换规则")?;
            (8, stage)
        }
        _ => return Ok(None),
    };
    Ok(Some(selected))
}

pub(crate) fn change_ending(player: &mut Value, ending: &str) {
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(crate) fn on_story_relic(current: &Value, player: &mut Value, id: &str) {
    match id {
        DOLL => change_ending(player, "ro5_ending_5"),
        PAINT if !has_relic(current, DOLL) => change_ending(player, "ro5_ending_3"),
        SCROLL if !has_relic(current, DOLL) => change_ending(player, "ro5_ending_4"),
        _ => {}
    }
}

pub(crate) fn ending_runes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
) -> Vec<RelicBuff> {
    if !has_relic(current, UNCEASING) || crate::portal::is_sky_zone(current, zone) {
        return Vec::new();
    }
    let features = crate::ext::ext_get(state, UNCEASING_FEATURES).unwrap_or(Value::Null);
    features.array_items().filter_map(Value::as_str)
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .collect()
}

pub(crate) fn story_choice_rewards(choice: &str) -> Option<Vec<(String, i64)>> {
    Some(match choice {
        // “点拨”先抽取交易条件，烛火只在后续接受交易时发放。
        "choice_ro5_heaven4_4" | "choice_ro5_heaven4_5" => Vec::new(),
        "choice_ro5_camp1_6" | "choice_ro5_camp2_6" | "choice_ro5_market_30" => Vec::new(),
        "choice_ro5_camp1_7" | "choice_ro5_camp2_7" => {
            vec![(UNCEASING.into(), 1), ("rogue_5_divinationkit".into(), 9)]
        }
        _ => return None,
    })
}

pub(crate) fn choice_stage(
    state: &mut PlayerState,
    pkg: &Package,
    choice: &str,
    current: &Value,
    event: &str,
) -> RuleResult<Option<String>> {
    match choice {
        _ if recall_battle(choice) => Ok(Some(RECALL_STAGE.into())),
        "choice_ro5_double5_5" => Ok(Some("ro5_e_t_8".into())),
        "choice_ro5_double5_6" => Ok(Some("ro5_t_8".into())),
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => Ok(Some("ro5_dv_5".into())),
        "choice_ro5_sala1_2" => Ok(Some("ro5_duel_1".into())),
        "choice_ro5_sala2_2" => Ok(Some("ro5_duel_2".into())),
        "choice_ro5_sala1_5" => Ok(Some("ro5_duel_3".into())),
        "choice_ro5_sala2_5" => Ok(Some("ro5_duel_4".into())),
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => {
            let id_list = pkg.rogue_module(THEME)
                .and_then(|row| row.table("Candle"))
                .and_then(|row| row.list("CandleBattleStageIdList")).or_internal("明烛试炼关卡配置缺失")?;
            let double = current["player"]["cursor"]["zone"].as_i64()
                .unwrap_or(1)
                >= 4;
            let stages: Vec<_> = dtnext_data::record::strings(Some(id_list))
                .filter(|id| id.ends_with("_b") == double)
                .collect();
            RuleError::internal_if(stages.is_empty(), "明烛试炼关卡池为空")?;
            let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("candleTrial|{event}")));
            Ok(Some(stages[rng_below(&mut rng, stages.len())].to_owned()))
        }
        _ => Ok(None),
    }
}

pub(crate) fn filter_scene(state: &mut PlayerState, pkg: &Package, current: &Value, scene: &mut Value) {
    if let Some(rows) = scene["choices"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, pkg, current, id) && crate::portal::sky_trade_available(state, id));
    }
    if let Some(rows) = scene["choiceAdditional"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, pkg, current, id) && crate::portal::sky_trade_available(state, id));
    }
}
