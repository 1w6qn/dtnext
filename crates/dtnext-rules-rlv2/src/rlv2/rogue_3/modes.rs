use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use dtnext_rules_core::prelude::*;
use dtnext_data::record::key_values;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::*;
use crate::ext::{ext_get_i64, ext_remove, ext_set, ext_set_i64};

const THEME: &str = "rogue_3";
const INTERVIEW: &str = "MONTH_TEAM";
const INVESTIGATION: &str = "CHALLENGE";
const INTERVIEW_CHAR: &[&str] = &["rlv2", "run", "samiInterviewCharacter"];

pub(in crate::rlv2) fn investigation(current: &Value) -> Option<u8> {
    let game = &current["game"];
    if game["theme"].as_str() != Some(THEME) || game["mode"].as_str() != Some(INVESTIGATION) {
        return None;
    }
    game["predefined"]
        .as_str()?
        .strip_prefix("rogue_3_challenge_")?
        .parse()
        .ok()
}

pub(in crate::rlv2) fn grant_gold(state: &mut PlayerState, player: &mut Value, count: i64) {
    add_property_i64(player, "gold", count);
    if count > 0 && player["state"] != "INIT" {
        run_counter_add(state, &["samiGold"], count);
    }
}

fn has_ending(outer: &Value) -> bool {
    outer["record"]["endingCnt"]["NORMAL"]
        .as_object()
        .is_some_and(|rows| {
            rows.values()
                .any(|value| value.as_i64().is_some_and(|n| n > 0))
        })
        || outer["record"]["bandGrade"]
            .as_object()
            .is_some_and(|rows| !rows.is_empty())
}

pub(in crate::rlv2) fn sync_outer(
    pkg: &Package,
    detail: &Record<'_>,
    outer: &mut Value,
    played: bool,
    now: i64,
) {
    let investigation_open = has_ending(outer) && super::super::rogue_3_story::expansion_open(detail, 1, now);
    if outer["collect"]["mode"]["NORMAL"].is_null() {
        outer["collect"]["mode"]["NORMAL"] = json!({"state":1,"progress":null});
    }
    let recruit = &mut outer["collect"]["recruitSet"]["recruit_group_random"];
    if recruit.is_null() || played && recruit["state"].i64_or_zero() < 1 {
        *recruit = json!({"state":i64::from(played),"progress":[0,1]});
    }
    for (mode, allowed) in [(INTERVIEW, played), (INVESTIGATION, investigation_open)] {
        let slot = &mut outer["collect"]["mode"][mode];
        if slot.is_null() || allowed && slot["state"].i64_or_zero() == 0 {
            *slot = json!({"state":i64::from(allowed),"progress":[0,1]});
        }
    }
    if played {
        let valid: Vec<_> = key_values(detail.list("MonthSquad"))
            .map(|(id, _)| id)
            .filter(|id| monthly::monthly_character(pkg, detail, THEME, id, now).is_some())
            .collect();
        outer["monthTeam"]["valid"] = json!(valid);
    }
    if !investigation_open
        && outer["collect"]["mode"][INVESTIGATION]["state"].i64_or_zero()
            == 0
    {
        return;
    }
    for (id, row) in key_values(detail.list("Challenges")) {
        let done = common::challenge_completed(outer, id);
        let open = common::challenge_requirement_met(detail, &row, |prerequisite| {
            common::challenge_completed(outer, prerequisite)
        });
        let field = &mut outer["challenge"]["grade"][id];
        *field = json!(if done { 2 } else { field.i64_or_zero().max(i64::from(open)) });
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mode: &str,
    id: &str,
    now: i64,
) -> RuleResult {
    RuleError::reject_if(mode == INTERVIEW && monthly::monthly_character(pkg, detail, THEME, id, now).is_none(), "该探索者档案尚未开放")?;
    if mode == INVESTIGATION {
        let mut outer = state
            .get(&["rlv2", "outer", THEME])
            .unwrap_or_else(|| json!({}));
        sync_outer(pkg, detail, &mut outer, true, now);
        RuleError::reject_if(outer["challenge"]["grade"][id].i64_or_zero() == 0, "该深入调查条目尚未开放")?;
    }
    Ok(())
}

// 初始收藏品按专题目录编号和 ArchiveComp.Relic 对应。
fn initial_relics(mode: &str, id: &str) -> &'static [&'static str] {
    match (mode, id) {
        (INTERVIEW, "month_team_1") => &["166"],
        (INTERVIEW, "month_team_2") => &["185"],
        (INTERVIEW, "month_team_3") => &["103"],
        (INTERVIEW, "month_team_4") => &["211"],
        (INTERVIEW, "month_team_5") => &["229"],
        (INTERVIEW, "month_team_6") => &["138"],
        (INTERVIEW, "month_team_7") => &["230"],
        (INTERVIEW, "month_team_8") => &["144"],
        (INVESTIGATION, "rogue_3_challenge_07") => &["071", "074", "077"],
        _ => &[],
    }
}

pub(in crate::rlv2) fn prepare_run(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    init: &Record<'_>,
    current: &mut Value,
    now: i64,
) -> RuleResult {
    let mode = current["game"]["mode"].str_or_empty()
        .to_owned();
    if mode == "NORMAL" {
        let random = state.get_i64(&[
            "rlv2",
            "outer",
            THEME,
            "collect",
            "recruitSet",
            "recruit_group_random",
            "state",
        ]);
        if random != Some(1) {
            if let Some(pending) = current["player"]["pending"].as_array_mut() {
                for event in pending {
                    if let Some(options) = event
                        .pointer_mut("/content/initRecruitSet/option")
                        .and_then(Value::as_array_mut)
                    {
                        options.retain(|option| option.as_str() != Some("recruit_group_random"));
                    }
                }
            }
        }
        return Ok(());
    }
    let id = current["game"]["predefined"].str_or_empty()
        .to_owned();
    let mut events = Vec::new();
    let numbers = initial_relics(&mode, &id);
    let relics = if mode == INVESTIGATION && numbers.is_empty() {
        super::super::opening::challenge_holdings(pkg, detail, THEME, &id)?.items
    } else if !numbers.is_empty() {
        let archive = detail
            .table("ArchiveComp").and_then(|row| row.table("Relic")).or_internal("缺少萨米开局收藏品目录")?;
        numbers.iter()
            .map(|number| {
                key_values(archive.list("Relic"))
                    .find(|(_, row)| row.str("OrderId") == Some(number))
                    .map(|(id, _)| id.to_owned())
                    .ok_or_else(|| RuleError::internal(format!("收藏品目录缺少编号 {number}")))
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    if !relics.is_empty() {
        events.push(pending_event(
            EventKind::GameInitModeRelic,
            0,
            json!({"initModeRelic":{"items":relics}}),
        ));
    }
    if mode == INTERVIEW {
        let member = monthly::monthly_member(pkg, detail, THEME, &id, now).or_internal("缺少探索者档案访谈对象")?;
        let character = monthly::build_character(pkg, THEME, member)?;
        events.push(pending_event(EventKind::GameInitTeam,0,json!({"initTeam":{
            "team":id,"chars":[{"charId":member.id,"tmplId":character["currentTmpl"],"uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}]
        }})));
        ext_set(state, INTERVIEW_CHAR, character)?;
    }
    let pending = current["player"]["pending"].as_array_mut().or_internal("缺少萨米开局事件")?;
    let bands = vec_strings(init, "InitialBandRelic");
    for mut event in std::mem::take(pending) {
        match event["type"].as_str() {
            Some("GAME_INIT_GIFT" | "GAME_INIT_SUPPORT") => continue,
            Some("GAME_INIT_RELIC") => {
                event["content"]["initRelic"]["items"] = band_options(bands.iter().cloned());
            }
            _ => {}
        }
        events.push(event);
    }
    super::super::opening::number_steps(&mut events, false);
    *pending = events;
    current["game"]["outer"] = json!({"support":false});
    if mode == INVESTIGATION {
        if let Some(max) = investigation_levels(detail, current).into_iter().flat_map(|rows| rows.records())
            .filter_map(|level| level.i64("Key")).filter(|&level| level > 0).max()
        {
            current["player"]["property"]["maxLevel"] = json!(max);
        }
        add_inventory_relic(current, "rogue_3_feature_explore", now);
        current["player"]["innerMission"] = json!(challenge_tasks(state, pkg, current, detail));
    }
    Ok(())
}

pub(in crate::rlv2) fn finish_opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    current: Value,
    event: Value,
) -> RuleResult<Vec<Value>> {
    let mut frame=crate::rlv2::common::RunFrame::from_working(state,current);
    let current=&mut frame.current;
    let pushes = if event["type"] == "GAME_INIT_TEAM" {
        let character = crate::ext::ext_get(state, INTERVIEW_CHAR)
            .or_internal("缺少待加入的访谈对象")?;
        current["troop"]["chars"]["1"] = character;
        ext_remove(state, INTERVIEW_CHAR)?;
        Vec::new()
    } else {
        let mut player = current["player"].take();
        let pushes = super::super::opening::grant_mode_relics(
            state, pkg, now, THEME, current, &mut player, &event,
        )?;
        current["player"] = player;
        pushes
    };
    frame.commit(state)?;
    Ok(pushes)
}

pub(in crate::rlv2) fn boss_stage(current: &Value, entropy: u64) -> Option<&'static str> {
    Some(match investigation(current)? {
        2 | 3 | 9 => "ro3_b_4",
        4 | 10 => "ro3_b_5",
        6 | 8 => "ro3_b_6",
        _ => ["ro3_b_4", "ro3_b_5", "ro3_b_6"][rng_below(&mut SeededRng::new(entropy), 3)],
    })
}

fn percentage(text: &str) -> Option<(i64, &str)> {
    let (digits, rest) = text.split_once('%')?;
    let value = digits.parse::<i64>().ok().filter(|&n| n >= 0)?;
    Some((value, rest))
}

pub(in crate::rlv2) fn battle_exp(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    kind: i64,
    outcome: &BattleOutcome,
    won: bool,
    stage: &str,
) -> Option<i64> {
    let challenge = investigation(current)?;
    let detail = pkg.rogue_detail(THEME)?;
    let config = detail.table("GameConst")?.str("ExploreExpOnKill")?;
    let scores: Vec<i64> = config
        .split(',')
        .filter_map(|text| text.parse().ok())
        .collect();
    let mut exp = 0_i64;
    let mut known = 0_i64;
    for (enemy, count) in &outcome.enemy_kills {
        let rank = pkg
            .record("enemy_handbook_table", "EnemyData", enemy)
            .and_then(|row| row.i64("EnemyLevel"))
            .unwrap_or(0);
        known = known.saturating_add(*count);
        exp = exp
            .saturating_add(count.saturating_mul(scores.get(rank as usize).copied().unwrap_or(0)));
    }
    exp = exp.saturating_add(
        outcome
            .kill_cnt
            .saturating_sub(known)
            .max(0)
            .saturating_mul(scores.first().copied().unwrap_or(0)),
    );
    let node = if challenge == 6 && kind == 1 && stage.starts_with("ro3_b_") {
        // The escort preset places a leader encounter on an ordinary tile.
        Some("BATTLE_BOSS")
    } else {
        pkg.enum_name("enum__Torappu_RoguelikeEventType", kind)
    };
    let node_factor = if won {
        relic_buffs(pkg, THEME, "rogue_3_feature_explore").into_iter().flatten()
            .filter(|buff| buff.key == "node_extra_exp" && buff.label_value("node") == node)
            .filter_map(|buff| buff.num("ratio"))
            .filter(|ratio| ratio.is_finite() && *ratio >= -1.0)
            .fold(100i64, |factor, ratio| factor.saturating_add((ratio * 100.0).round() as i64))
    } else { 100 };
    let conditions = current["game"]["predefined"].as_str()
        .and_then(|id| detail.dict_record("Challenges", id))
        .and_then(|row| row.list("ChallengeConditionDes"));
    let base = dtnext_data::record::strings(conditions).find_map(|text| {
        let (n, tail) = percentage(text.strip_prefix("调查熟练度获取效率+")?)?;
        tail.starts_with("，将遭遇").then_some(n)
    }).unwrap_or(0);
    let per_use = dtnext_data::record::strings(conditions).find_map(|text| {
        let (n, tail) = percentage(text.strip_prefix("使用密文板时调查熟练度获取效率永久提升")?)?;
        tail.is_empty().then_some(n)
    });
    let added = per_use.map_or(0, |n| {
        ext_get_i64(state, &["rlv2", "run", "totemsUsed"]).unwrap_or(0).max(0).saturating_mul(n)
    });
    let mode_factor = 100i64.saturating_add(base).saturating_add(added);
    Some(exp.saturating_mul(node_factor).saturating_mul(mode_factor) / 10_000)
}

pub(in crate::rlv2) fn retreat_cost(pkg: &Package, current: &Value, node_type: i64) -> Option<i64> {
    investigation(current)?;
    let rule = relic_buffs(pkg, THEME, "rogue_3_feature_explore")?
        .into_iter()
        .find(|buff| buff.key == "resume_on_battle_fail")?;
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type)?;
    if rule.text("node")?.split(',').any(|ty| node == ty.trim()) {
        return None;
    }
    Some((rule.num("cost_max_hp")? as i64).max(0))
}

pub(in crate::rlv2) fn retreat(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    node_type: i64,
    battle_index: Option<&str>,
    zone: i64,
    node_index: &str,
) -> RuleResult<bool> {
    let cost = some_or!(retreat_cost(pkg, current, node_type), return Ok(false));
    let hp = player["property"]["hp"]["max"]
        .as_i64()
        .unwrap_or(1)
        .saturating_sub(cost)
        .max(1);
    player["property"]["hp"] = json!({"max":hp,"current":hp});
    if let Some(pending) = player["pending"].as_array_mut() {
        pending.retain(|event| {
            !(event["type"].as_str() == Some("BATTLE") && event["index"].as_str() == battle_index)
        });
        player["state"] = json!(if pending.is_empty() {
            "WAIT_MOVE"
        } else {
            "PENDING"
        });
    }
    let cursor = player["cursor"].clone();
    if let Some(trace) = player["trace"].as_array_mut() {
        if node_type & 3 != 0 && trace.last() == Some(&cursor) {
            state.remove_value_with_delta(&[
                "rlv2", "current", "map", "zones", &zone.to_string(), "nodes", node_index, "fts",
            ])?;
            trace.pop();
            player["cursor"]["position"] = trace
                .last()
                .filter(|previous| previous["zone"] == cursor["zone"])
                .map(|previous| previous["position"].clone())
                .unwrap_or(Value::Null);
        }
    }
    state.save_part(RunSection::Player, &*player)?;
    ext_remove(state, &["rlv2", "battle"])?;
    Ok(true)
}

fn investigation_levels<'a>(detail: &Record<'a>, current: &Value) -> Option<dtnext_data::List<'a>> {
    let investigation = investigation(current)?;
    detail.table("DetailConst")?.dict_record("PredefinedLevelTable",
        &format!("CHALLENGE_0_rogue_3_challenge_{investigation:02}"),
    )?.list("Levels")
}

/// Deployment slots are applied from the current level on battle entry,
/// never added to persistent squad capacity or accumulated again on a retry.
pub(in crate::rlv2) fn investigation_deploy_bonus(detail: &Record<'_>, current: &Value) -> i64 {
    let current_level = current["player"]["property"]["level"].i64_or_zero();
    investigation_levels(detail, current).into_iter().flat_map(|levels| levels.records())
        .filter(|row| row.i64("Key").is_some_and(|level| level > 0 && level <= current_level))
        .filter_map(|row| row.table("Value")?.i64("BattleCharLimitUp"))
        .fold(0, i64::saturating_add)
}

pub(in crate::rlv2) fn level_table(
    detail: &Record<'_>,
    current: &Value,
) -> Option<Vec<super::super::battle::LevelRow>> {
    let levels = investigation_levels(detail, current)?;
    Some(
        (0..levels.len())
            .filter_map(|index| {
                let row = levels.table(index)?;
                let data = row.table("Value")?;
                Some(super::super::battle::LevelRow {
                    level: row.i64("Key")?,
                    exp: data.i64_or_zero("Exp"),
                    population_up: data.i64_or_zero("PopulationUp"),
                    squad_capacity_up: data.i64_or_zero("SquadCapacityUp"),
                    max_hp_up: data.i64_or_zero("MaxHpUp"),
                })
            })
            .collect(),
    )
}

pub(in crate::rlv2) fn boss_tools(
    pkg: &Package, detail: &Record<'_>, current: &Value, battle_id: &str, now: i64, rewards: &mut Vec<Value>,
) {
    if !relic_buffs(pkg, THEME, "rogue_3_feature_explore").into_iter().flatten().any(|buff| {
        buff.key == "boss_extra_3_in_1" && buff.text("pool_id").as_deref() == Some("pool_explore_tools")
    }) {
        return;
    }
    let tools = current["inventory"]["exploreTool"].as_object();
    let pool: Vec<_> = key_values(detail.list("ExploreTools"))
        .filter(|(id, _)| !tools.is_some_and(|slots| slots.values().any(|tool| tool["id"] == *id)))
        .map(|(id, _)| id.to_owned()).collect();
    let items: Vec<_> = pick_n(seed(now, THEME, &format!("boss-tools|{battle_id}")), &pool, 3)
        .into_iter().enumerate().map(|(sub, id)| json!({"id":id,"count":1,"sub":sub})).collect();
    if !items.is_empty() {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
    }
}

pub(in crate::rlv2) fn gain_tool(
    state: &mut PlayerState, current: &mut Value, id: &str, count: i64, now: i64,
) -> RuleResult {
    add_explore_tool(current, id, count, now);
    state.set_value(&["rlv2", "outer", THEME, "challenge", "collect", "exploreTool", id],
        json!({"state":2,"progress":null}))?;
    Ok(())
}

pub(in crate::rlv2) fn level_rewards(
    detail: &Record<'_>,
    current: &Value,
    battle_id: &str,
    now: i64,
    levels: i64,
    rewards: &mut Vec<Value>,
) {
    if investigation(current).is_none() || levels <= 0 {
        return;
    }
    let mut pool = item_pool(detail, THEME, "relic");
    let owned = current["inventory"]["relic"].as_object();
    pool.retain(|id| {
        !owned.is_some_and(|items| items.values().any(|relic| relic["id"].as_str() == Some(id)))
    });
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!("investigation-prize|{battle_id}"),
    ));
    for _ in 0..levels.min(pool.len() as i64) {
        let index = rng_below(&mut rng, pool.len());
        let id = pool.remove(index);
        rewards.push(json!({"index":rewards.len(),"done":0,"exDrop":3,
            "items":[{"id":id,"count":1,"sub":0}]}));
    }
}

pub(in crate::rlv2) fn record_battle(
    state: &mut PlayerState,
    pkg: &Package,
    _snapshot: &Value,
    outcome: &BattleOutcome,
    won: bool,
    perfect: bool,
) {
    if outcome.interrupt {
        return;
    }
    let game = state.run_part(RunSection::Game)
        .unwrap_or(Value::Null);
    if game["theme"].as_str() != Some(THEME) {
        return;
    }
    match game["mode"].as_str() {
        Some(INTERVIEW) => {
            let task = pkg.rogue_detail(THEME).and_then(|detail| monthly::month_objective(
                pkg, &detail, THEME, game["predefined"].as_str()?, game["start"].as_i64()?,
            ));
            if let Some(task) = task {
                run_counter_add(state, &["samiInterviewTask"], task.for_battle(outcome));
            }
        }
        Some(INVESTIGATION) => {
            run_counter_add(state, &["samiKills"], outcome.kill_cnt.max(0));
            run_counter_add(state, &["samiPerfect"], i64::from(won && perfect));
        }
        _ => {}
    }
}

pub(in crate::rlv2) fn refresh_investigation_tasks(
    state: &mut PlayerState,
    pkg: &Package,
) -> RuleResult {
    if state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() != Some(INVESTIGATION)
        || current_theme(state).as_deref() != Some(THEME)
    {
        return Ok(());
    }
    let Some(current) = state.get(&["rlv2", "current"]) else { return Ok(()) };
    let Some(detail) = pkg.rogue_detail(THEME) else { return Ok(()) };
    record_vision(state, &current)?;
    let tasks = json!(challenge_tasks(state, pkg, &current, &detail));
    if tasks != current["player"]["innerMission"] {
        state.set_value(&["rlv2", "current", "player", "innerMission"], tasks)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn challenge_tasks(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
) -> Vec<Value> {
    let id = some_or!(current["game"]["predefined"].as_str(), return Vec::new());
    let row = some_or!(detail.dict_record("Challenges", id), return Vec::new());
    let mut list: Vec<_> = key_values(row.list("ChallengeTasks")).collect();
    list.sort_by_key(|(id, _)| *id);
    list.into_iter()
        .filter_map(|(id, task)| {
            let kind = task.str("CompletionClass")?;
            let params = task.list("CompletionParams")?;
            let target: i64 = params.str(0)?.parse().ok()?;
            let arg = params.str(1).unwrap_or_default();
            let count = |state: &mut PlayerState, key| {
                ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
            };
            let value = match kind {
                "LEVEL_REACH" => current["player"]["property"]["level"].i64_or_zero(),
                "CERTAIN_ZONE_ENTER" => {
                    i64::from(current["map"]["zones"].as_object().is_some_and(|zones| {
                        zones.values().any(|zone| zone["id"].as_str() == Some(arg))
                    }))
                }
                "CHAR_RECRUIT_RARITY" => current["troop"]["chars"].object_values()
                    .filter(|ch| {
                        ch["charId"]
                            .as_str()
                            .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
                            .and_then(|row| row.i64("Rarity"))
                            .is_some_and(|rarity| arg.split(',').any(|id| id.parse() == Ok(rarity)))
                    })
                    .count() as i64,
                "NODE_ENTER" => arg
                    .split(',')
                    .filter_map(|kind| {
                        ext_get_i64(state, &["rlv2", "run", "visitedNodeTypes", kind])
                    })
                    .fold(0_i64, i64::saturating_add),
                "VISION_REACH" => i64::from(
                    exploration::vision_value(&current["module"])
                        .max(count(state, "samiMaxVision"))
                        >= arg.parse().unwrap_or(i64::MAX),
                ),
                "ITEM_GET" if arg == "GOLD" => count(state, "samiGold"),
                "ITEM_GET" if arg == "RELIC" => count(state, "samiRelics"),
                "BATTLE_STATE" => count(state, "samiPerfect"),
                "ENEMY_KILL" => count(state, "samiKills"),
                "TOTEM_USE" => count(state, "totemsUsed"),
                _ => 0,
            };
            Some(json!({"taskId":id,"tmpl":kind,"progress":[value.clamp(0,target.max(0)),target]}))
        })
        .collect()
}

pub(in crate::rlv2) fn record_vision(state: &mut PlayerState, current: &Value) -> RuleResult {
    if investigation(current) == Some(4) {
        let path = ["rlv2", "run", "samiMaxVision"];
        let vision = exploration::vision_value(&current["module"]);
        if vision > ext_get_i64(state, &path).unwrap_or(0) {
            ext_set_i64(state, &path, vision)?;
        }
    }
    Ok(())
}
