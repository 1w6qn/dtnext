use super::super::battle_reward::grant_reward_item;
use super::super::*;
use crate::grant::{RewardBundle, grant_rewards_with_chars};

const THEME: &str = "rogue_1";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const LAST_SUPPORT: &[&str] = &["rlv2", "progress", THEME, "lastSupport"];
const PLAYED: &[&str] = &["rlv2", "progress", THEME, "playedNormal"];
const INITIAL_TEAM: &[&str] = &["rlv2", "run", "phantomInitialTeam"];
const RANDOM_GROUP: &str = "recruit_group_random";

fn out_of_order() -> RuleError {
    RuleError::bad_request("请先完成当前古堡开局步骤")
}

fn highest_clear(outer: &Value) -> Option<i64> {
    let grades = outer
        .pointer("/record/modeGrade/NORMAL")
        .and_then(Value::as_object);
    let clears_by_mode = grades
        .into_iter()
        .flat_map(|grades| grades.iter())
        .filter(|(_, count)| count.as_i64().unwrap_or(0) > 0)
        .filter_map(|(grade, _)| grade.parse::<i64>().ok());
    let endings = outer
        .pointer("/record/bandGrade")
        .and_then(Value::as_object);
    let clears = endings
        .into_iter()
        .flat_map(|bands| bands.values())
        .filter_map(Value::as_object)
        .flat_map(|grades| grades.iter())
        .filter(|(ending, _)| ending.starts_with("ro_ending_"))
        .filter_map(|(_, grade)| grade.as_i64().filter(|grade| *grade >= 0));
    clears_by_mode.chain(clears).max()
}

fn played_normal(state: &mut PlayerState, outer: &Value) -> bool {
    crate::ext::ext_get_i64(state, PLAYED) == Some(1)
        || outer
            .pointer("/record/modeCnt/NORMAL")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > 0
        || outer
            .pointer("/record/stageCnt")
            .and_then(Value::as_object)
            .is_some_and(|rows| !rows.is_empty())
        || outer
            .pointer("/bp/point")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > 0
}

fn enroll_time(detail: &Record<'_>, id: &str) -> Option<i64> {
    scrap::row(detail, "Enrolls", id)?.i64("EnrollTime")
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> Result<(), RuleError> {
    if current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    let outer = state.get(OUTER).unwrap_or_default();
    let topic = pkg
        .record(RLV2_TABLE, "Topics", THEME)
        .ok_or_else(|| RuleError::internal("古堡主题内容缺失"))?;
    if now < topic.i64("StartTime").unwrap_or(0) {
        return Err(RuleError::bad_request("古堡尚未开放"));
    }
    let cooldown_field = if mode == "MONTH_TEAM" {
        "MonthModeReOpenCoolDown"
    } else {
        "OrdiModeReOpenCoolDown"
    };
    let cooldown = pkg
        .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.i64(cooldown_field))
        .unwrap_or(60);
    let previous = outer
        .pointer("/record/last")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if previous > 0 && now < previous.saturating_add(cooldown) {
        return Err(RuleError::bad_request("古堡尚在重新开局冷却中"));
    }
    let id = args.predefined_id.as_deref().unwrap_or_default();
    let grade = args.mode_grade;
    match mode {
        "EASY" if id.is_empty() && grade == 0 => Ok(()),
        "NORMAL" if id.is_empty() => {
            let enabled = grade <= 3
                || highest_clear(&outer).is_some_and(|last| grade <= last.saturating_add(1))
                || outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"]
                    .as_i64()
                    .is_some_and(|value| value > 0);
            if !enabled {
                return Err(RuleError::bad_request("请先通关相应难度的正式调查"));
            }
            Ok(())
        }
        "MONTH_TEAM" if grade == 0 && played_normal(state, &outer) => {
            let row = scrap::row(detail, "MonthSquad", id)
                .ok_or_else(|| RuleError::bad_request("未知月度小队"))?;
            if topic.i64("FullStoredTime").is_some_and(|time| now >= time)
                || (now >= row.i64("StartTime").unwrap_or(0)
                    && row.i64("EndTime").is_some_and(|end| now < end))
            {
                Ok(())
            } else {
                Err(RuleError::bad_request("该月度小队尚未开放"))
            }
        }
        "CHALLENGE"
            if grade == 0
                && enroll_time(detail, "rogue_1_enroll_1").is_some_and(|time| now >= time)
                && (highest_clear(&outer).is_some()
                    || outer
                        .pointer("/record/bandCnt")
                        .and_then(Value::as_object)
                        .is_some_and(|rows| !rows.is_empty())
                    || outer
                        .pointer("/collect/mode/CHALLENGE/state")
                        .and_then(Value::as_i64)
                        == Some(1)) =>
        {
            Ok(())
        }
        _ => Err(RuleError::bad_request("该古堡行动模式尚未解锁")),
    }
}

pub(crate) fn record_normal_exploration(
    state: &mut PlayerState,
    current: &Value,
    outer: &mut Value,
) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, PLAYED, 1)?;
    crate::ext::ext_set_i64(
        state,
        LAST_SUPPORT,
        i64::from(current.pointer("/map/zones/3").is_some()),
    )?;
    outer["collect"]["mode"]["MONTH_TEAM"]["state"] = json!(1);
    outer["collect"]["recruitSet"][RANDOM_GROUP]["state"] = json!(1);
    Ok(())
}

pub(crate) fn sync_modes(pkg: &Package, outer: &mut Value, now: i64) {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let clear = highest_clear(outer);
    for (mode, enabled) in [
        (
            "MONTH_TEAM",
            outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64() == Some(1),
        ),
        (
            "CHALLENGE",
            clear.is_some()
                && enroll_time(&detail, "rogue_1_enroll_1").is_some_and(|time| now >= time),
        ),
    ] {
        let entry = &mut outer["collect"]["mode"][mode];
        if enabled || entry.is_null() {
            *entry = json!({"state":i64::from(enabled),"progress":[i64::from(enabled),1]});
        }
    }
    if outer["collect"]["mode"]["MONTH_TEAM"]["state"] == 1 {
        let stored = pkg
            .record(RLV2_TABLE, "Topics", THEME)
            .and_then(|topic| topic.i64("FullStoredTime"))
            .is_some_and(|time| now >= time);
        let valid: Vec<_> = detail
            .list("MonthSquad")
            .into_iter()
            .flat_map(|rows| {
                (0..rows.len()).filter_map(move |i| {
                    let entry = rows.table(i)?;
                    let row = entry.table("Value")?;
                    let active = row.i64("StartTime").unwrap_or(0) <= now
                        && row.i64("EndTime").is_some_and(|end| now < end);
                    (stored || active).then(|| entry.str("Key")).flatten()
                })
            })
            .collect();
        if !outer["monthTeam"].is_object() {
            outer["monthTeam"] = json!({"reward":{},"mission":{}});
        }
        outer["monthTeam"]["valid"] = json!(valid);
    }
    if outer["collect"]["mode"]["CHALLENGE"]["state"] == 1 {
        if !outer["challenge"].is_object() {
            outer["challenge"] = json!({"reward":{},"grade":{},"collect":{},"highScore":{}});
        }
        if let Some(rows) = detail.list("Challenges") {
            for id in (0..rows.len()).filter_map(|i| rows.table(i)?.str("Key")) {
                if outer["challenge"]["grade"][id].is_null() {
                    outer["challenge"]["grade"][id] = json!(1);
                }
            }
        }
    }
}

fn numbered_relic(rng: &mut SeededRng, first: usize, count: usize) -> String {
    format!("rogue_1_relic_c{:02}", first + rng_below(rng, count))
}

fn positive_relic(detail: &Record<'_>, rng: &mut SeededRng) -> Option<String> {
    let rows = detail.list("Items")?;
    let ids: Vec<_> = (0..rows.len())
        .filter_map(|i| rows.table(i))
        .filter_map(|entry| {
            let id = entry.str("Key")?;
            let row = entry.table("Value")?;
            let unlock = row.str("UnlockCondDesc").unwrap_or_default();
            (row.i64("Type") == Some(9)
                && matches!(row.i64("Rarity"), Some(2 | 3))
                && row.i64("SubType").unwrap_or(0) == 0
                && unlock.is_empty()
                && !id.starts_with("rogue_1_relic_sp"))
            .then_some(id)
        })
        .collect();
    (!ids.is_empty()).then(|| ids[rng_below(rng, ids.len())].to_owned())
}

fn mode_relics(detail: &Record<'_>, game: &Value, rng: &mut SeededRng) -> Vec<String> {
    let mode = game["mode"].as_str().unwrap_or_default();
    let id = game["predefined"].as_str().unwrap_or_default();
    let suffixes: &[&str] = match mode {
        "EASY" => &["a01"],
        "MONTH_TEAM" => match id {
            "month_team_1" => &["m07"],
            "month_team_2" => &["r05"],
            "month_team_3" => &["q31"],
            "month_team_4" => &["r35"],
            "month_team_5" => &["q07"],
            "month_team_6" => &["q33"],
            "month_team_7" => &["r29"],
            "month_team_8" => &["n09"],
            _ => &[],
        },
        "CHALLENGE" => match id {
            "rogue_1_challenge_02" => &["sp01", "q35"],
            "rogue_1_challenge_03" => &["m07", "r32"],
            "rogue_1_challenge_04" => &["a17", "q17", "q21", "m12"],
            "rogue_1_challenge_05" => &["a14", "q33", "q34", "m12"],
            "rogue_1_challenge_06" => &["m10", "m11", "m12"],
            "rogue_1_challenge_07" => &["r30", "r31", "m03"],
            "rogue_1_challenge_08" => &["q35", "sp06", "sp07"],
            "rogue_1_challenge_09" => &["r29", "r36"],
            "rogue_1_challenge_10" => &["r31", "r32", "q28"],
            "rogue_1_challenge_11" => &["r33", "r34"],
            "rogue_1_challenge_12" => &["r05", "r10", "r13"],
            _ => &[],
        },
        _ => &[],
    };
    let mut items: Vec<_> = suffixes
        .iter()
        .map(|suffix| format!("rogue_1_relic_{suffix}"))
        .collect();
    if id == "rogue_1_challenge_06" {
        items.push(numbered_relic(rng, 1, 6));
    } else if mode == "NORMAL" {
        let grade = game["modeGrade"].as_i64().unwrap_or(0);
        let negative = match grade {
            13.. => Some((7, 6)),
            4..=12 => Some((1, 6)),
            3 => Some((13, 4)),
            _ => None,
        };
        if let Some((first, count)) = negative {
            items.push(numbered_relic(rng, first, count));
            items.extend(positive_relic(detail, rng));
        }
    }
    items
}

fn predefined_team(
    pkg: &Package,
    detail: &Record<'_>,
    game: &Value,
) -> Result<Vec<Value>, RuleError> {
    let id = game["predefined"].as_str().unwrap_or_default();
    let monthly = game["mode"] == "MONTH_TEAM";
    let members = if monthly {
        scrap::row(detail, "MonthSquad", id)
            .and_then(|row| row.list("TeamChars"))
            .ok_or_else(|| RuleError::internal("月度小队干员数据缺失"))?
    } else if id == "rogue_1_challenge_01" {
        return [
            "char_508_aguard",
            "char_509_acast",
            "char_510_amedic",
            "char_511_asnipe",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, id)| fixed_character(pkg, id, index, false))
        .collect();
    } else {
        return Ok(Vec::new());
    };
    (0..members.len())
        .map(|index| {
            let id = members
                .table(index)
                .and_then(|row| row.str("TeamCharId"))
                .ok_or_else(|| RuleError::internal("月度小队干员 ID 缺失"))?;
            fixed_character(pkg, id, index, true)
        })
        .collect()
}

fn fixed_character(
    pkg: &Package,
    id: &str,
    index: usize,
    monthly: bool,
) -> Result<Value, RuleError> {
    let mut character = mercenary::character(pkg, id, index as i64 + 1)
        .ok_or_else(|| RuleError::internal("古堡预设干员养成数据缺失"))?;
    character["type"] = json!(if monthly { "MONTHLY" } else { "FREE" });
    character["potentialRank"] = json!(5);
    character["favorPoint"] = json!(crate::intimacy::load_max_favor(pkg));
    if character["evolvePhase"] == 2 {
        for skill in character["skills"].as_array_mut().into_iter().flatten() {
            skill["specializeLevel"] = json!(3);
        }
    }
    Ok(character)
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    init: &Record<'_>,
    game: &mut Value,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Vec<Value>, RuleError> {
    let outer = state.get(OUTER).unwrap_or_default();
    let normal = matches!(game["mode"].as_str(), Some("NORMAL" | "EASY"));
    let support = normal
        && crate::ext::ext_get_i64(state, LAST_SUPPORT)
            .map_or_else(|| has_reached_zone3(&outer["record"]), |flag| flag > 0);
    game["outer"] = json!({"support":support});
    let mut rng = SeededRng::new(seed(now, THEME, &game.to_string()));
    let mut events = Vec::new();
    let relics = mode_relics(detail, game, &mut rng);
    if !relics.is_empty() {
        events.push((
            "GAME_INIT_MODE_RELIC",
            "initModeRelic",
            json!({"items":relics}),
        ));
    }
    let team = predefined_team(pkg, detail, game)?;
    if !team.is_empty() {
        let previews: Vec<_> = team
            .iter()
            .map(|ch| {
                json!({
                    "charId":ch["charId"],"tmplId":null,"uniEquipIdOfChar":null,"type":ch["type"],
                })
            })
            .collect();
        events.push((
            "GAME_INIT_TEAM",
            "initTeam",
            json!({"chars":previews,"team":game["predefined"]}),
        ));
        crate::ext::ext_set(state, INITIAL_TEAM, json!(team))?;
    }
    let bands: Map<_, _> = vec_strings(init, "InitialBandRelic")
        .into_iter()
        .filter(|id| !normal || outer["collect"]["band"][id]["state"].as_i64() == Some(1))
        .enumerate()
        .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1})))
        .collect();
    if bands.is_empty() {
        return Err(RuleError::internal("古堡没有可用分队"));
    }
    events.push(("GAME_INIT_RELIC", "initRelic", json!({"items":bands})));
    if support {
        let choices = startbuff_choices(pkg, THEME, detail, now, pool_config);
        if choices
            .as_object()
            .is_some_and(|choices| !choices.is_empty())
        {
            events.push((
                "GAME_INIT_SUPPORT",
                "initSupport",
                json!({"scene":{
                    "id":startbuff_scene(THEME),"choices":choices,
                }}),
            ));
        }
    }
    let random_unlocked = !normal
        || played_normal(state, &outer)
        || outer["collect"]["recruitSet"][RANDOM_GROUP]["state"].as_i64() == Some(1);
    let groups: Vec<_> = vec_strings(init, "InitialRecruitGroup")
        .into_iter()
        .filter(|id| random_unlocked || id != RANDOM_GROUP)
        .collect();
    if !groups.is_empty() {
        events.push((
            "GAME_INIT_RECRUIT_SET",
            "initRecruitSet",
            json!({"option":groups}),
        ));
        events.push((
            "GAME_INIT_RECRUIT",
            "initRecruit",
            json!({"tickets":[],"showChar":[],"team":null}),
        ));
    }
    let total = events.len();
    Ok(events
        .into_iter()
        .enumerate()
        .map(|(i, (kind, field, mut content))| {
            content["step"] = json!([i + 1, total]);
            pending_event(kind, i as i64 + 1, json!({(field):content}))
        })
        .collect())
}

pub(in crate::rlv2) fn finish_initial_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let mut current = state.get(&["rlv2", "current"]).ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    if player["state"] != "INIT" {
        return Err(out_of_order());
    }
    let pending = player["pending"].as_array_mut().ok_or_else(out_of_order)?;
    let Some(event) = pending.first() else {
        return Ok(false);
    };
    let mut candidate = state.fork();
    match event["type"].as_str() {
        Some("GAME_INIT_MODE_RELIC") => {
            let detail = pkg
                .record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("古堡主题内容缺失"))?;
            let items = event
                .pointer("/content/initModeRelic/items")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(out_of_order)?;
            pending.remove(0);
            for id in items {
                grant_reward_item(
                    &mut candidate,
                    pkg,
                    THEME,
                    &detail,
                    &mut player,
                    &mut current,
                    &json!({"id":id,"count":1}),
                    now,
                )?;
            }
        }
        Some("GAME_INIT_TEAM") => {
            let team =
                crate::ext::ext_get(&mut candidate, INITIAL_TEAM).ok_or_else(out_of_order)?;
            for character in team.as_array().ok_or_else(out_of_order)? {
                let id = character["instId"].as_i64().ok_or_else(out_of_order)?;
                current["troop"]["chars"][id.to_string()] = character.clone();
            }
            crate::ext::ext_remove(&mut candidate, INITIAL_TEAM)?;
            pending.remove(0);
        }
        Some("GAME_INIT_RECRUIT") => {
            let tickets = event
                .pointer("/content/initRecruit/tickets")
                .and_then(Value::as_array)
                .filter(|tickets| !tickets.is_empty())
                .ok_or_else(out_of_order)?;
            if !tickets.iter().all(|ticket| {
                ticket.as_str().is_some_and(|id| {
                    matches!(
                        current["inventory"]["recruit"][id]["state"].as_i64(),
                        Some(2 | 3)
                    )
                })
            }) {
                return Err(out_of_order());
            }
            return Ok(false);
        }
        _ => return Err(out_of_order()),
    }
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    candidate.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    candidate.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    *state = candidate;
    Ok(true)
}

pub(in crate::rlv2) fn choose_support(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mut current: Value,
    choice: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Result<SelectChoiceOutcome, RuleError> {
    let mut player = current["player"].clone();
    let pending = player["pending"].as_array_mut().ok_or_else(out_of_order)?;
    let offered = pending.first().is_some_and(|head| {
        head["type"] == "GAME_INIT_SUPPORT"
            && head["content"]["initSupport"]["scene"]["choices"][choice].as_i64() == Some(1)
    });
    if !offered {
        return Err(out_of_order());
    }
    pending.remove(0);
    let start = current["game"]["start"].as_i64().unwrap_or(now);
    let draw = || {
        let pool = item_pool(detail, THEME, "relic");
        pick_pool_n(
            seed(start, THEME, choice),
            &pool,
            1,
            pool_config,
            PoolKind::ItemRelic,
        )
        .pop()
        .ok_or_else(|| RuleError::internal("古堡开局支援收藏品池为空"))
    };
    let (id, count) = match choice {
        "choice_startbuff_1" => ("rogue_1_hp".into(), 3),
        "choice_startbuff_2" => ("rogue_1_population".into(), 2),
        "choice_startbuff_3" => ("rogue_1_gold".into(), 5),
        "choice_startbuff_4" => {
            player["property"]["gold"] = json!(0);
            (draw()?, 1)
        }
        "choice_startbuff_5" => {
            let population = &mut player["property"]["population"];
            let max = population["max"].as_i64().unwrap_or(0);
            let used = population["cost"].as_i64().unwrap_or(0);
            if max <= used {
                return Err(RuleError::bad_request("希望不足"));
            }
            population["max"] = json!(max - 1);
            (draw()?, 1)
        }
        "choice_startbuff_6" => ("rogue_1_relic_r01".into(), 1),
        _ => return Err(out_of_order()),
    };
    let item = json!({"id":id,"type":"ITEM","count":count});
    let push_messages = if id == "rogue_1_hp" {
        apply_resource_gain(&mut player["property"], &id, count);
        Vec::new()
    } else {
        grant_reward_item(
            state,
            pkg,
            THEME,
            detail,
            &mut player,
            &mut current,
            &item,
            now,
        )?
    };
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    Ok(SelectChoiceOutcome {
        items: vec![item],
        push_messages,
    })
}

fn challenge_task<'a>(challenge: &Record<'a>) -> Option<Record<'a>> {
    scrap::row(challenge, "ChallengeTasks", challenge.str("DefaultTaskId")?)
}

fn challenge_target(task: &Record<'_>) -> Option<i64> {
    task.list("CompletionParams")?
        .str(0)?
        .parse::<i64>()
        .ok()
        .filter(|target| *target > 0)
}

pub(in crate::rlv2) fn opening_mission(detail: &Record<'_>, id: &str) -> Option<Value> {
    let task = challenge_task(&scrap::row(detail, "Challenges", id)?)?;
    Some(json!([{"tmpl":task.str("CompletionClass")?,"progress":[0,challenge_target(&task)?]}]))
}

fn challenge_progress(
    state: &mut PlayerState,
    challenge: &Record<'_>,
    player: &Value,
) -> Option<(&'static str, i64, i64)> {
    let task = challenge_task(challenge)?;
    let params = task.list("CompletionParams")?;
    let target = challenge_target(&task)?;
    let count = |state: &mut PlayerState, key| {
        crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
    };
    let sum = |state: &mut PlayerState, key| {
        params
            .str(1)
            .unwrap_or_default()
            .split(',')
            .map(|value| crate::ext::ext_get_i64(state, &["rlv2", "run", key, value]).unwrap_or(0))
            .sum::<i64>()
    };
    let (kind, progress) = match (task.str("CompletionClass")?, params.str(1)) {
        ("NODE_ENTER", _) => ("NODE_ENTER", sum(state, "visitedNodeTypes")),
        ("ZONE_ENTER", _) => ("ZONE_ENTER", player["cursor"]["zone"].as_i64().unwrap_or(0)),
        ("ITEM_COST", Some("GOLD")) => ("ITEM_COST", count(state, "goldSpent")),
        ("CHAR_RECRUIT", _) => ("CHAR_RECRUIT", sum(state, "recruitedProfessions")),
        ("ITEM_GET", Some("GOLD")) => ("ITEM_GET", count(state, "goldGained")),
        ("ITEM_GET", Some("POPULATION")) => ("ITEM_GET", count(state, "hopeGained")),
        ("ITEM_GET", Some("RELIC")) => ("ITEM_GET", count(state, "gainedRelics")),
        ("ENEMY_ESCAPE", _) => ("ENEMY_ESCAPE", count(state, "enemyEscapes")),
        _ => return None,
    };
    Some((kind, progress.min(target), target))
}

fn assign_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    definition: &Record<'_>,
    key: &str,
) -> Result<Vec<Value>, RuleError> {
    let rewards = definition
        .list(key)
        .map(|rows| RewardBundle::from_list(pkg, rows))
        .unwrap_or_default();
    Ok(grant_rewards_with_chars(state, pkg, now, &rewards)?.reward_items)
}

pub(in crate::rlv2) fn refresh_mission(state: &mut PlayerState, pkg: &Package, player: &mut Value) {
    let Some(game) = state.get(&["rlv2", "current", "game"]) else {
        return;
    };
    if game["theme"] != THEME || game["mode"] != "CHALLENGE" {
        return;
    }
    let Some(id) = game["predefined"].as_str() else {
        return;
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let Some(challenge) = scrap::row(&detail, "Challenges", id) else {
        return;
    };
    if let Some((kind, current, target)) = challenge_progress(state, &challenge, player) {
        player["innerMission"] = json!([{"tmpl":kind,"progress":[current,target]}]);
    }
}

pub(in crate::rlv2) fn recruit(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    char_id: &str,
    cost: i64,
    upgraded: bool,
    assist: bool,
    temporary: bool,
) {
    run_counter_add(state, &["hopeSpent"], cost);
    if upgraded {
        run_counter_add(state, &["upgradedChars"], 1);
    } else {
        run_counter_add(
            state,
            &[if assist {
                "assistRecruits"
            } else {
                "hiredChars"
            }],
            1,
        );
        if temporary {
            run_counter_add(state, &["tempRecruits"], 1);
        }
        if let Some(profession) = pkg
            .record(
                crate::char_ops::CHARACTER_TABLE,
                crate::char_ops::CHARS_CONTAINER,
                char_id,
            )
            .and_then(|row| {
                let mask = row.i64("Profession")?;
                pkg.enum_name(
                    "enum__Torappu_ProfessionID",
                    i64::from(mask.trailing_zeros()),
                )
            })
        {
            run_counter_add(state, &["recruitedProfessions", profession], 1);
        }
    }
    refresh_mission(state, pkg, player);
}

pub(crate) fn settle_predefined(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Ok(None);
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let mode = current["game"]["mode"].as_str();
    if mode == Some("CHALLENGE") {
        let Some(challenge) = scrap::row(&detail, "Challenges", id) else {
            return Ok(None);
        };
        let Some((_, value, target)) = challenge_progress(state, &challenge, &current["player"])
        else {
            return Ok(None);
        };
        let before = outer["challenge"]["reward"][id].as_i64() == Some(1)
            || outer["challenge"]["grade"][id].as_i64() == Some(2);
        let complete = !before && value >= target;
        let items = if complete {
            let items = assign_rewards(state, pkg, now, &challenge, "Rewards")?;
            outer["challenge"]["reward"][id] = json!(1);
            outer["challenge"]["grade"][id] = json!(2);
            items
        } else {
            Vec::new()
        };
        let progress = if before {
            Value::Null
        } else {
            json!([value, target])
        };
        let tasks = if before {
            Vec::new()
        } else {
            vec![json!({"taskId":challenge.str("DefaultTaskId"),"progress":progress})]
        };
        return Ok(Some(json!({
            "items":items,"before":before,"complete":complete,"tasks":tasks,"score":0,"isHighScore":false,
            "mission":{"before":before,"complete":complete,"process":progress},
        })));
    }
    if mode != Some("MONTH_TEAM") {
        return Ok(None);
    }
    let Some(row) = scrap::row(&detail, "MonthSquad", id) else {
        return Ok(None);
    };
    let reached = current["player"]["cursor"]["zone"].as_i64().unwrap_or(0);
    let target = row
        .str("ZoneId")
        .and_then(|id| id.strip_prefix("zone_"))
        .and_then(|id| id.parse::<i64>().ok())
        .unwrap_or(3);
    if reached > 0 {
        if let Some(chat) = row.str("ChatId").filter(|chat| !chat.is_empty()) {
            let previous = outer["collect"]["chat"][chat].as_i64().unwrap_or(0);
            outer["collect"]["chat"][chat] = json!(previous.max(reached));
        }
    }
    let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
    let complete = !before && reached >= target;
    let points = outer["bp"]["point"].as_i64().unwrap_or(0);
    let mut to = points;
    let items = if complete {
        let items = assign_rewards(state, pkg, now, &row, "Items")?;
        outer["monthTeam"]["reward"][id] = json!(1);
        let during_original_period = pkg
            .record(RLV2_TABLE, "Topics", THEME)
            .and_then(|topic| topic.i64("FullStoredTime"))
            .is_some_and(|time| now < time)
            && row.i64("EndTime").is_some_and(|end| now < end);
        if during_original_period {
            let cap = super::super::sample_cap(pkg, THEME, now).unwrap_or(i64::MAX);
            to = points
                .saturating_add(row.i64("TokenRewardNum").unwrap_or(0))
                .min(cap)
                .max(points);
        }
        items
    } else {
        Vec::new()
    };
    Ok(Some(
        json!({"bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
        "mission":{"before":before,"complete":complete,"process":[reached,target]}}),
    ))
}
