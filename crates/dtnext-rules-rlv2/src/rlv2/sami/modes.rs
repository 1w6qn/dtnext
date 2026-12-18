//! 探索者档案、深入调查及其局外报酬。
use dtnext_data::record::key_values;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::*;
use crate::ext::{ext_get_i64, ext_remove, ext_set, ext_set_i64};
use dtnext_rules_core::reward::{RewardBundle};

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

fn completed(outer: &Value, id: &str) -> bool {
    outer["challenge"]["grade"][id].as_i64() == Some(2)
        || outer["challenge"]["reward"][id].as_i64() == Some(1)
}

fn monthly_character<'a>(
    pkg: &Package,
    detail: &Record<'a>,
    id: &str,
    now: i64,
) -> Option<&'a str> {
    let topic = pkg.record(RLV2_TABLE, "Topics", THEME)?;
    let row = scrap::row(detail, "MonthSquad", id)?;
    let archived = topic
        .i64("FullStoredTime")
        .is_some_and(|stored| stored > 0 && now >= stored);
    let active = row
        .i64("StartTime")
        .zip(row.i64("EndTime"))
        .is_some_and(|(start, end)| (start..end).contains(&now));
    if now < topic.i64("StartTime")? || !(active || archived) {
        return None;
    }
    row.list("TeamChars")?.table(0)?.str("TeamCharId")
}

fn interview_character(pkg: &Package, id: &str) -> Result<Value, RuleError> {
    let mut character = super::super::mercenary::character(pkg, id, 1)
        .ok_or_else(|| RuleError::internal("萨米访谈对象养成数据缺失"))?;
    character["type"] = json!("MONTHLY");
    character["potentialRank"] = json!(5);
    character["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg));
    character["upgradeLimited"] = json!(true);
    character["upgradePhase"] = json!(0);
    for skill in character["skills"].as_array_mut().into_iter().flatten() {
        skill["specializeLevel"] = json!(3);
    }
    if let Some(module) = dtnext_rules_core::equipment::char_equips(pkg, id)
        .into_iter()
        .find(|equip| equip.show_phase == 2)
    {
        character["equip"][&module.id] = json!({"hide":0,"locked":0,"level":3});
        character["currentEquip"] = json!(module.id);
    }
    Ok(character)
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
    let investigation_open = has_ending(outer) && super::super::sami_story::expansion_open(detail, 1, now);
    if outer["collect"]["mode"]["NORMAL"].is_null() {
        outer["collect"]["mode"]["NORMAL"] = json!({"state":1,"progress":null});
    }
    let recruit = &mut outer["collect"]["recruitSet"]["recruit_group_random"];
    if recruit.is_null() || played && recruit["state"].as_i64().unwrap_or(0) < 1 {
        *recruit = json!({"state":i64::from(played),"progress":[0,1]});
    }
    for (mode, allowed) in [(INTERVIEW, played), (INVESTIGATION, investigation_open)] {
        let slot = &mut outer["collect"]["mode"][mode];
        if slot.is_null() || allowed && slot["state"].as_i64().unwrap_or(0) == 0 {
            *slot = json!({"state":i64::from(allowed),"progress":[0,1]});
        }
    }
    if played {
        let valid: Vec<_> = key_values(detail.list("MonthSquad"))
            .map(|(id, _)| id)
            .filter(|id| monthly_character(pkg, detail, id, now).is_some())
            .collect();
        outer["monthTeam"]["valid"] = json!(valid);
    }
    if !investigation_open
        && outer["collect"]["mode"][INVESTIGATION]["state"]
            .as_i64()
            .unwrap_or(0)
            == 0
    {
        return;
    }
    let mut challenges: Vec<_> = key_values(detail.list("Challenges")).collect();
    challenges.sort_by_key(|(id, row)| (row.i64("ChallengeGroup"), row.i64("SortId"), *id));
    let required = [0, 1, 3, 1];
    let mut totals = [0; 5];
    let mut previous = None;
    for (id, row) in challenges {
        let Some(group @ 1..=4) = row.i64("ChallengeGroup") else {
            continue;
        };
        let group = group as usize;
        let done = completed(outer, id);
        let open = totals[group - 1] >= required[group - 1]
            && previous.is_none_or(|(prior_group, prior_done)| prior_group != group || prior_done);
        let field = &mut outer["challenge"]["grade"][id];
        *field = json!(if done {
            2
        } else {
            field.as_i64().unwrap_or(0).max(i64::from(open))
        });
        totals[group] += usize::from(done);
        previous = Some((group, done));
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mode: &str,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if mode == INTERVIEW && monthly_character(pkg, detail, id, now).is_none() {
        return Err(RuleError::bad_request("该探索者档案尚未开放"));
    }
    if mode == INVESTIGATION {
        let mut outer = state
            .get(&["rlv2", "outer", THEME])
            .unwrap_or_else(|| json!({}));
        sync_outer(pkg, detail, &mut outer, true, now);
        if outer["challenge"]["grade"][id].as_i64().unwrap_or(0) == 0 {
            return Err(RuleError::bad_request("该深入调查条目尚未开放"));
        }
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
        (INVESTIGATION, "rogue_3_challenge_01") => &["033"],
        (INVESTIGATION, "rogue_3_challenge_02") => &["139", "140"],
        (INVESTIGATION, "rogue_3_challenge_03") => &["194", "196"],
        (INVESTIGATION, "rogue_3_challenge_04") => &["202", "235"],
        (INVESTIGATION, "rogue_3_challenge_05") => &["236", "201"],
        (INVESTIGATION, "rogue_3_challenge_07") => &["071", "074", "077"],
        (INVESTIGATION, "rogue_3_challenge_08") => &["208", "232", "233"],
        (INVESTIGATION, "rogue_3_challenge_09") => &["106", "204"],
        (INVESTIGATION, "rogue_3_challenge_10") => &["093", "095"],
        (INVESTIGATION, "rogue_3_challenge_11") => &["209", "210", "234"],
        (INVESTIGATION, "rogue_3_challenge_13") => &["192", "207", "213"],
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
) -> Result<(), RuleError> {
    let mode = current["game"]["mode"]
        .as_str()
        .unwrap_or_default()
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
    let id = current["game"]["predefined"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut events = Vec::new();
    let numbers = initial_relics(&mode, &id);
    if !numbers.is_empty() {
        let archive = detail
            .table("ArchiveComp")
            .and_then(|row| row.table("Relic"))
            .ok_or_else(|| RuleError::internal("缺少萨米开局收藏品目录"))?;
        let relics = numbers
            .iter()
            .map(|number| {
                key_values(archive.list("Relic"))
                    .find(|(_, row)| row.str("OrderId") == Some(number))
                    .map(|(id, _)| id)
                    .ok_or_else(|| RuleError::internal(format!("收藏品目录缺少编号 {number}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        events.push(pending_event(
            "GAME_INIT_MODE_RELIC",
            1,
            json!({"initModeRelic":{"items":relics}}),
        ));
    }
    if mode == INTERVIEW {
        let char_id = monthly_character(pkg, detail, &id, now)
            .ok_or_else(|| RuleError::internal("缺少探索者档案访谈对象"))?;
        let character = interview_character(pkg, char_id)?;
        events.push(pending_event("GAME_INIT_TEAM",1,json!({"initTeam":{
            "team":id,"chars":[{"charId":char_id,"tmplId":null,"uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}]
        }})));
        ext_set(state, INTERVIEW_CHAR, character)?;
    }
    let pending = current["player"]["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("缺少萨米开局事件"))?;
    let mut bands = vec_strings(init, "InitialBandRelic");
    if id == "rogue_3_challenge_03" {
        bands.retain(|band| band != "rogue_3_band_3");
    }
    for mut event in std::mem::take(pending) {
        match event["type"].as_str() {
            Some("GAME_INIT_GIFT" | "GAME_INIT_SUPPORT") => continue,
            Some("GAME_INIT_RELIC") => {
                event["content"]["initRelic"]["items"] = Value::Object(
                    bands
                        .iter()
                        .enumerate()
                        .map(|(index, band)| (index.to_string(), json!({"id":band,"count":1})))
                        .collect(),
                );
            }
            _ => {}
        }
        events.push(event);
    }
    let total = events.len();
    for (index, event) in events.iter_mut().enumerate() {
        event["index"] = json!(format!("e_{index}"));
        if let Some(body) = event["content"]
            .as_object_mut()
            .and_then(|body| body.values_mut().next())
        {
            body["step"] = json!([index + 1, total]);
        }
    }
    *pending = events;
    current["game"]["outer"] = json!({"support":false});
    if mode == INVESTIGATION {
        current["player"]["property"]["maxLevel"] = json!(50);
        add_inventory_relic(current, "rogue_3_feature_explore", now);
        current["player"]["innerMission"] = json!(challenge_tasks(state, pkg, current, detail));
    }
    Ok(())
}

pub(in crate::rlv2) fn finish_opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    mut current: Value,
) -> Result<Option<Vec<Value>>, RuleError> {
    let pending = current["player"]["pending"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let event = pending.first().cloned().unwrap_or(Value::Null);
    let Some(kind @ ("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) = event["type"].as_str() else {
        if !crate::rlv2::recruit::initial_tickets_processed(pending, &current) {
            return Err(RuleError::bad_request("请先完成萨米初始招募与装备选择"));
        }
        return Ok(None);
    };
    let mut candidate = state.fork();
    let mut player = current["player"].take();
    if let Some(queue) = player["pending"].as_array_mut() {
        queue.remove(0);
    }
    let mut pushes = Vec::new();
    if kind == "GAME_INIT_TEAM" {
        let character = crate::ext::ext_get(&mut candidate, INTERVIEW_CHAR)
            .ok_or_else(|| RuleError::internal("缺少待加入的访谈对象"))?;
        current["troop"]["chars"]["1"] = character;
        ext_remove(&mut candidate, INTERVIEW_CHAR)?;
    } else {
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("缺少萨米主题内容"))?;
        for id in event["content"]["initModeRelic"]["items"]
            .as_array()
            .into_iter()
            .flatten()
        {
            pushes.extend(grant_reward_item(
                &mut candidate,
                pkg,
                THEME,
                &detail,
                &mut player,
                &mut current,
                &json!({"id":id,"count":1}),
                now,
            )?);
        }
    }
    current["player"] = player;
    candidate.set_value(&["rlv2", "current"], current)?;
    *state = candidate;
    Ok(Some(pushes))
}

pub(in crate::rlv2) fn boss_stage(current: &Value, entropy: u64) -> Option<&'static str> {
    Some(match investigation(current)? {
        2 | 3 | 9 => "ro3_b_4",
        4 | 10 => "ro3_b_5",
        6 | 8 => "ro3_b_6",
        _ => ["ro3_b_4", "ro3_b_5", "ro3_b_6"][rng_below(&mut SeededRng::new(entropy), 3)],
    })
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
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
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
    let node_factor = match kind {
        _ if !won => 100,
        1 if challenge == 6 && stage.starts_with("ro3_b_") => 300,
        2 => 150,
        4 => 300,
        _ => 100,
    };
    let mut mode_factor = match challenge {
        8..=10 => 120,
        11..=13 => 150,
        _ => 100,
    };
    if challenge == 12 {
        let declarations = ext_get_i64(state, &["rlv2", "run", "totemsUsed"]).unwrap_or(0);
        mode_factor += declarations.max(0).saturating_mul(5);
    }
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
) -> Result<bool, RuleError> {
    let Some(cost) = retreat_cost(pkg, current, node_type) else {
        return Ok(false);
    };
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
    state.set_value(&["rlv2", "current", "player"], player.clone())?;
    ext_remove(state, &["rlv2", "battle"])?;
    Ok(true)
}

pub(in crate::rlv2) fn level_table(
    detail: &Record<'_>,
    current: &Value,
) -> Option<Vec<super::super::battle::LevelRow>> {
    let investigation = investigation(current)?;
    let constants = detail.table("DetailConst")?;
    let levels = scrap::row(
        &constants,
        "PredefinedLevelTable",
        &format!("CHALLENGE_0_rogue_3_challenge_{investigation:02}"),
    )?
    .list("Levels")?;
    Some(
        (0..levels.len())
            .filter_map(|index| {
                let row = levels.table(index)?;
                let data = row.table("Value")?;
                Some(super::super::battle::LevelRow {
                    level: row.i64("Key")?,
                    exp: data.i64("Exp").unwrap_or(0),
                    population_up: data.i64("PopulationUp").unwrap_or(0),
                    squad_capacity_up: data.i64("SquadCapacityUp").unwrap_or(0),
                    max_hp_up: data.i64("MaxHpUp").unwrap_or(0),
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
) -> Result<(), RuleError> {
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
    _snapshot: &Value,
    outcome: &BattleOutcome,
    won: bool,
    perfect: bool,
) {
    if outcome.interrupt {
        return;
    }
    let game = state
        .get(&["rlv2", "current", "game"])
        .unwrap_or(Value::Null);
    if game["theme"].as_str() != Some(THEME) {
        return;
    }
    match game["mode"].as_str() {
        Some(INTERVIEW) => {
            let count = match game["predefined"].as_str() {
                Some("month_team_1") => [
                    "token_10005_mgllan_drone1",
                    "token_10005_mgllan_drone2",
                    "token_10005_mgllan_drone3",
                ]
                .into_iter()
                .filter_map(|id| outcome.deployments.get(id).copied())
                .fold(0_i64, i64::saturating_add),
                Some("month_team_2") => outcome
                    .deployments
                    .get("char_2012_typhon")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_3") => outcome
                    .skill_triggers
                    .get("skchr_sntlla_2")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_4") => outcome
                    .skill_triggers
                    .get("skchr_threye_2")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_5") => outcome
                    .deployments
                    .get("char_350_surtr")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_6") => outcome
                    .deployments
                    .get("token_10030_mlyss_wtrman")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_7") => outcome
                    .deployments
                    .get("token_10002_kalts_mon3tr")
                    .copied()
                    .unwrap_or(0),
                Some("month_team_8") => outcome
                    .deployments
                    .get("char_291_aglina")
                    .copied()
                    .unwrap_or(0),
                _ => 0,
            };
            run_counter_add(state, &["samiInterviewTask"], count);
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
) -> Result<(), RuleError> {
    if state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() != Some(INVESTIGATION)
        || current_theme(state).as_deref() != Some(THEME)
    {
        return Ok(());
    }
    let Some(current) = state.get(&["rlv2", "current"]) else { return Ok(()) };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else { return Ok(()) };
    record_vision(state, &current)?;
    let tasks = json!(challenge_tasks(state, pkg, &current, &detail));
    if tasks != current["player"]["innerMission"] {
        state.set_value(&["rlv2", "current", "player", "innerMission"], tasks)?;
    }
    Ok(())
}

fn challenge_tasks(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
) -> Vec<Value> {
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Vec::new();
    };
    let Some(row) = scrap::row(detail, "Challenges", id) else {
        return Vec::new();
    };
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
                "LEVEL_REACH" => current["player"]["property"]["level"].as_i64().unwrap_or(0),
                "CERTAIN_ZONE_ENTER" => {
                    i64::from(current["map"]["zones"].as_object().is_some_and(|zones| {
                        zones.values().any(|zone| zone["id"].as_str() == Some(arg))
                    }))
                }
                "CHAR_RECRUIT_RARITY" => current["troop"]["chars"]
                    .as_object()
                    .into_iter()
                    .flat_map(|chars| chars.values())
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

fn grant(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    row: &Record<'_>,
    field: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let items = row
        .list(field)
        .map(|list| RewardBundle::from_list(pkg, list))
        .unwrap_or_default();
    (pkg.services.grant)(state, pkg, now, &items)?;
    Ok(items
        .into_iter()
        .map(|item| json!({"id":item.id,"type":item.item_type,"count":item.count}))
        .collect())
}

pub(crate) fn settle_challenge(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    outer: &mut Value,
    current: &Value,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Ok(None);
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let Some(row) = scrap::row(&detail, "Challenges", id) else {
        return Ok(None);
    };
    let before = completed(outer, id);
    let tasks = if before {
        Vec::new()
    } else {
        challenge_tasks(state, pkg, current, &detail)
    };
    let complete = !tasks.is_empty()
        && tasks.iter().all(|task| {
            task["progress"][0]
                .as_i64()
                .zip(task["progress"][1].as_i64())
                .is_some_and(|(n, target)| target > 0 && n >= target)
        });
    let mut items = Vec::new();
    if complete {
        items = grant(state, pkg, &row, "Rewards", now)?;
        outer["challenge"]["grade"][id] = json!(2);
        outer["challenge"]["reward"][id] = json!(1);
        sync_outer(pkg, &detail, outer, true, now);
    }
    let process = tasks
        .first()
        .map(|task| task["progress"].clone())
        .unwrap_or(Value::Null);
    let score = ext_get_i64(state, &["rlv2", "run", "samiExp"])
        .unwrap_or(0)
        .max(0);
    let best = &mut outer["challenge"]["highScore"][id];
    let record = score > best.as_i64().unwrap_or(0);
    if record {
        *best = json!(score);
    }
    Ok(Some(
        json!({"items":items,"before":before,"complete":complete,"tasks":tasks,
        "score":score,"isHighScore":record,"mission":{"before":before,"complete":complete,"process":process}}),
    ))
}

pub(in crate::rlv2) fn record_vision(state: &mut PlayerState, current: &Value) -> Result<(), RuleError> {
    if investigation(current) == Some(4) {
        let path = ["rlv2", "run", "samiMaxVision"];
        let vision = exploration::vision_value(&current["module"]);
        if vision > ext_get_i64(state, &path).unwrap_or(0) {
            ext_set_i64(state, &path, vision)?;
        }
    }
    Ok(())
}

pub(crate) fn settle_month_team(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    outer: &mut Value,
    current: &Value,
    points: i64,
    cap: i64,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Ok(None);
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let Some(row) = scrap::row(&detail, "MonthSquad", id) else {
        return Ok(None);
    };
    let start = current["game"]["start"].as_i64().unwrap_or(now);
    if monthly_character(pkg, &detail, id, start).is_none() {
        return Ok(None);
    }
    let target = match id {
        "month_team_1" => 25,
        "month_team_7" => 20,
        _ => 10,
    };
    let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
    let delta = ext_get_i64(state, &["rlv2", "run", "samiInterviewTask"]).unwrap_or(0);
    let previous = outer["monthTeam"]["mission"][id][0]
        .as_i64()
        .unwrap_or(0)
        .max(0);
    let progress = if before {
        previous
    } else {
        previous.saturating_add(delta).max(0)
    };
    outer["monthTeam"]["mission"][id] = json!([progress, target]);
    let complete = !before && progress >= target;
    let mut items = Vec::new();
    let mut to = points;
    if complete {
        items = grant(state, pkg, &row, "Items", now)?;
        outer["monthTeam"]["reward"][id] = json!(1);
        let period = row.i64("EndTime").is_some_and(|end| now < end);
        let stored = pkg
            .record(RLV2_TABLE, "Topics", THEME)
            .and_then(|topic| topic.i64("FullStoredTime"));
        if period && stored.is_some_and(|end| now < end) {
            to = points
                .saturating_add(row.i64("TokenRewardNum").unwrap_or(0))
                .min(cap)
                .max(points);
        }
    }
    if let Some(chat) = row.str("ChatId") {
        let floor = current["map"]["zones"]
            .as_object()
            .into_iter()
            .flat_map(|zones| zones.values())
            .filter_map(|zone| {
                zone["id"]
                    .as_str()?
                    .strip_prefix("zone_")?
                    .parse::<i64>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        outer["collect"]["chat"][chat] =
            json!(floor.max(outer["collect"]["chat"][chat].as_i64().unwrap_or(0)));
    }
    Ok(Some(
        json!({"bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
        "mission":{"before":before,"complete":complete,"process":[progress,target]}}),
    ))
}
