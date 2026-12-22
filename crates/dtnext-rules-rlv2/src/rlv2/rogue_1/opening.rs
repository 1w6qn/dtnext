use dtnext_rules_core::prelude::*;
use super::super::battle_reward::RunRewards;
use super::super::opening::sync_months;
use super::super::*;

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
    let clears_by_mode = outer["record"]["modeGrade"]["NORMAL"].object_entries()
        .filter(|(_, count)| count.i64_or_zero() > 0)
        .filter_map(|(grade, _)| grade.parse::<i64>().ok());
    let clears = common::band_grades(outer)
        .filter(|(ending, grade)| ending.starts_with("ro_ending_") && *grade >= 0)
        .map(|(_, grade)| grade);
    clears_by_mode.chain(clears).max()
}

fn played_normal(state: &mut PlayerState, outer: &Value) -> bool {
    crate::ext::ext_get_i64(state, PLAYED) == Some(1)
        || outer["record"]["modeCnt"]["NORMAL"].i64_or_zero()
            > 0
        || outer["record"]["stageCnt"].as_object()
            .is_some_and(|rows| !rows.is_empty())
        || outer["bp"]["point"].i64_or_zero()
            > 0
}

fn available_month(row: &Record<'_>, stored: bool, now: i64) -> bool {
    stored || (now >= row.i64_or_zero("StartTime") && row.i64("EndTime").is_some_and(|end| now < end))
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    let outer = state.get(OUTER).unwrap_or_default();
    let topic = pkg.rogue_topic(THEME).or_internal("古堡主题内容缺失")?;
    let cooldown_field = if mode == "MONTH_TEAM" {
        "MonthModeReOpenCoolDown"
    } else {
        "OrdiModeReOpenCoolDown"
    };
    let cooldown = pkg.rogue_root()
        .and_then(|root| root.table("Constant")?.i64(cooldown_field))
        .unwrap_or(60);
    let previous = outer["record"]["last"].i64_or_zero();
    RuleError::reject_if(previous > 0 && now < previous.saturating_add(cooldown), "古堡尚在重新开局冷却中")?;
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
            RuleError::reject_if(!enabled, "请先通关相应难度的正式调查")
        }
        "MONTH_TEAM" if grade == 0 && played_normal(state, &outer) => {
            let row = detail.dict_record("MonthSquad", id).or_bad_request("未知月度小队")?;
            let stored = topic.i64("FullStoredTime").is_some_and(|time| now >= time);
            RuleError::reject_if(!available_month(&row, stored, now), "该月度小队尚未开放")
        }
        "CHALLENGE"
            if grade == 0
                && common::enrollment_open(detail, Some("rogue_1_enroll_1"), now)
                && (highest_clear(&outer).is_some()
                    || outer["record"]["bandCnt"].as_object()
                        .is_some_and(|rows| !rows.is_empty())
                    || outer["collect"]["mode"]["CHALLENGE"]["state"].as_i64()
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
) -> RuleResult {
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
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let clear = highest_clear(outer);
    for (mode, enabled) in [
        (
            "MONTH_TEAM",
            outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64() == Some(1),
        ),
        (
            "CHALLENGE",
            clear.is_some()
                && common::enrollment_open(&detail, Some("rogue_1_enroll_1"), now),
        ),
    ] {
        let entry = &mut outer["collect"]["mode"][mode];
        if enabled || entry.is_null() {
            *entry = json!({"state":i64::from(enabled),"progress":[i64::from(enabled),1]});
        }
    }
    if outer["collect"]["mode"]["MONTH_TEAM"]["state"] == 1 {
        let stored = pkg.rogue_topic(THEME)
            .and_then(|topic| topic.i64("FullStoredTime"))
            .is_some_and(|time| now >= time);
        sync_months(outer, &detail, |row| available_month(row, stored, now));
    }
    if outer["collect"]["mode"]["CHALLENGE"]["state"] == 1 {
        if !outer["challenge"].is_object() {
            outer["challenge"] = json!({"reward":{},"grade":{},"collect":{},"highScore":{}});
        }
        for id in detail.records("Challenges").filter_map(|row| row.str("Key")) {
            if outer["challenge"]["grade"][id].is_null() {
                outer["challenge"]["grade"][id] = json!(1);
            }
        }
    }
}

fn random_curse(pkg: &Package, detail: &Record<'_>, kind: &str, rng: &mut SeededRng) -> RuleResult<String> {
    RuleError::reject_if(!pkg.allows_custom_rlv2_rules(), "当前原包未定义古堡负面收藏品的抽取权重")?;
    let mut ids: Vec<_> = dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id, row)| {
        let name = row.str("Name")?;
        let subtype = row.i64_or_zero("SubType");
        (pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType",subtype)==Some("CURSE")
            && match kind {
                "manuscript" => name.starts_with("剧作家手稿："),
                "reforged" => name.ends_with("（重铸）"),
                _ => !name.starts_with("剧作家手稿：") && !name.ends_with("（重铸）"),
            }).then_some(id)
    }).collect();
    ids.sort_unstable();
    if ids.is_empty() { return Err(RuleError::bad_request("当前原包没有该类开局收藏品")); }
    Ok(ids[rng_below(rng,ids.len())].to_owned())
}

fn positive_relic(pkg:&Package, detail:&Record<'_>, rng:&mut SeededRng) -> RuleResult<String> {
    RuleError::reject_if(!pkg.allows_custom_rlv2_rules(),"当前原包未定义古堡正面收藏品的抽取范围或权重")?;
    let policy = &crate::rlv2::catalog::table("rogue_1.opening")["positiveRarities"];
    let ids = dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id,row)| {
        let rarity = row.i64_or_zero("Rarity");
        (pkg.enum_name("enum__Torappu_RoguelikeGameItemType",row.i64_or_zero("Type")) == Some("RELIC")
            && policy.as_array()?.iter().any(|r|r.as_i64()==Some(rarity))
            && row.i64_or_zero("SubType")==0 && row.nonempty_str("UnlockCondDesc").is_none()
            && !id.starts_with("rogue_1_relic_sp")).then_some(id)
    }).collect();
    super::battle::draw(rng,ids).map(str::to_owned).or_bad_request("古堡正面收藏品池无可用候选")
}

fn named_relic(detail:&Record<'_>, name:&str) -> RuleResult<String> {
    let mut matching=dtnext_data::record::key_values(detail.list("Items"))
        .filter_map(|(id,row)| (row.str("Name")==Some(name) && detail.dict_record("Relics",id).is_some()).then_some(id));
    let id=matching.next().ok_or_else(||RuleError::bad_request(format!("原包中没有名为{name}的收藏品")))?;
    RuleError::reject_if(matching.next().is_some(),"原包内开局收藏品名称不唯一")?;
    Ok(id.to_owned())
}

fn mode_relics(pkg:&Package, detail:&Record<'_>, game:&Value, rng:&mut SeededRng) -> RuleResult<Vec<String>> {
    let mode=game["mode"].str_or_empty();
    let id=game["predefined"].str_or_empty();
    let grade=game["modeGrade"].i64_or_zero();
    let effects=super::super::difficulty_effects::at(pkg,THEME,mode,grade);
    let mut items=Vec::new();
    if mode=="MONTH_TEAM" {
        RuleError::reject_if(!pkg.allows_custom_rlv2_rules(),
            "月度小队原包没有该队的初始收藏品绑定")?;
        let monthly=&crate::rlv2::catalog::table("rogue_1.opening")["monthly"];
        let relic=monthly.get(id).and_then(Value::as_str).or_bad_request("没有该月度小队的开局藏品配置")?;
        if detail.dict_record("Relics",relic).is_none() {return Err(RuleError::bad_request("月度小队的开局藏品不在当前包中"));}
        items.push(relic.to_owned());
    } else if mode=="EASY" {
        items.push(effects.opening_relic().map(str::to_owned).or_bad_request("原包未指明古堡观光的支援藏品")?);
    } else if mode=="CHALLENGE" {
        let challenge=detail.dict_record("Challenges",id).or_bad_request("当前原包没有该项古堡调查")?;
        for line in dtnext_data::record::strings(challenge.list("ChallengeConditionDes")) {
            let Some(names)=line.strip_prefix("初始持有收藏品").or_else(||line.strip_prefix("初始拥有收藏品")) else {continue;};
            let (known,random)=names.strip_suffix("及一件随机负面收藏品").map_or((names,false),|fixed|(fixed,true));
            for name in known.split('、') { items.push(named_relic(detail,name)?); }
            if random { items.push(random_curse(pkg,detail,"normal",rng)?); }
        }
    } else if mode=="NORMAL" {
        let category=if effects.enabled("start.reforged") { Some("reforged") }
            else if effects.enabled("start.negative") { Some("normal") }
            else if effects.enabled("start.manuscript") { Some("manuscript") } else { None };
        if let Some(category)=category {
            items.push(random_curse(pkg,detail,category,rng)?);
            items.push(positive_relic(pkg,detail,rng)?);
        }
    }
    Ok(items)
}

fn predefined_team(pkg: &Package, detail: &Record<'_>, game: &Value) -> RuleResult<Vec<Value>> {
    let id = game["predefined"].str_or_empty();
    let monthly = game["mode"] == "MONTH_TEAM";
    let members = if monthly {
        detail.dict_record("MonthSquad", id)
            .and_then(|row| row.list("TeamChars")).or_internal("月度小队干员数据缺失")?
    } else {
        let requested = detail.dict_record("Challenges",id).into_iter()
            .flat_map(|row| dtnext_data::record::strings(row.list("ChallengeConditionDes")))
            .find_map(|line| super::super::difficulty_effects::number_after(line,"以","名精英干员开始探索"));
        let Some(count) = requested else { return Ok(Vec::new()); };
        RuleError::reject_if(!pkg.allows_custom_rlv2_rules(),
            "原包只指定初始精英干员人数，没有该调查的名单")?;
        let team=crate::rlv2::catalog::table("rogue_1.opening")["predefinedTeams"].get(id)
            .and_then(Value::as_array).or_bad_request("古堡调查缺少初始精英干员名单")?;
        let unique=team.iter().filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>();
        RuleError::reject_if(count<=0 || count as usize!=team.len() || team.len()!=unique.len(),
            "古堡调查的初始名单与原包指定的人数不一致")?;
        return team.iter().enumerate().map(|(index,v)| {
            let id=v.as_str().or_internal("初始精英干员缺少 ID")?;
            let _native=pkg.rogue_root().and_then(|root| root.table("Constant")?.dict_record("PredefinedChars",id))
                .or_bad_request("初始精英干员不在当前包的预设表")?;
            fixed_character(pkg,id,index,false)
        }).collect();
    };
    (0..members.len())
        .map(|index| {
            let id = members
                .table(index).and_then(|row| row.str("TeamCharId")).or_internal("月度小队干员 ID 缺失")?;
            fixed_character(pkg, id, index, true)
        })
        .collect()
}

fn fixed_character(pkg: &Package, id: &str, index: usize, monthly: bool) -> RuleResult<Value> {
    let mut character = mercenary::character(pkg, id, index as i64 + 1)
        .or_internal("古堡预设干员养成数据缺失")?;
    character["type"] = json!(if monthly { "MONTHLY" } else { "FREE" });
    character["potentialRank"] = json!(5);
    character["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg).or_internal("内容包缺少干员信赖上限")?);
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
) -> RuleResult<Vec<Value>> {
    let outer = state.get(OUTER).unwrap_or_default();
    let normal = matches!(game["mode"].as_str(), Some("NORMAL" | "EASY"));
    let support = normal
        && crate::ext::ext_get_i64(state, LAST_SUPPORT)
            .map_or_else(|| has_reached_zone3(&outer["record"]), |flag| flag > 0);
    game["outer"] = json!({"support":support});
    let mut rng = SeededRng::new(seed(now, THEME, &game.to_string()));
    let mut events = OpeningEvents::default();
    events.mode_relics(&mode_relics(pkg, detail, game, &mut rng)?);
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
        events.push("GAME_INIT_TEAM", "initTeam", json!({"chars":previews,"team":game["predefined"]}));
        crate::ext::ext_set(state, INITIAL_TEAM, json!(team))?;
    }
    let bands = band_options(vec_strings(init, "InitialBandRelic").into_iter()
        .filter(|id| !normal || outer["collect"]["band"][id]["state"].as_i64() == Some(1)));
    RuleError::internal_if(bands.as_object().is_none_or(Map::is_empty), "古堡没有可用分队")?;
    events.bands(bands);
    if support {
        let choices = startbuff_choices(pkg, THEME, detail, now, pool_config)?;
        if choices.as_object().is_some_and(|choices| !choices.is_empty()) {
            events.support(THEME, choices, 0);
        }
    }
    let random_unlocked = !normal
        || played_normal(state, &outer)
        || outer["collect"]["recruitSet"][RANDOM_GROUP]["state"].as_i64() == Some(1);
    let groups = recruit_groups(init, random_unlocked);
    if !groups.is_empty() {
        events.recruit(groups, None);
    }
    Ok(events.finish(THEME))
}

pub(in crate::rlv2) fn finish_initial_event(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<bool> {
    let mut current = state.get(&["rlv2", "current"]).ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    if player["state"] != "INIT" {
        return Err(out_of_order());
    }
    let pending = player["pending"].as_array_mut().ok_or_else(out_of_order)?;
    let event = some_or!(pending.first(), return Ok(false));
    if event["type"] == "GAME_INIT_RECRUIT" {
        return recruit::initial_tickets_processed(std::slice::from_ref(event), &current)
            .then_some(false)
            .ok_or_else(out_of_order);
    }
    let event = pending.remove(0);
    state.try_update(|candidate| {
        match event["type"].as_str() {
            Some("GAME_INIT_MODE_RELIC") => {
                super::super::opening::grant_mode_relics(
                    candidate, pkg, now, THEME, &mut current, &mut player, &event,
                )?;
            }
            Some("GAME_INIT_TEAM") => {
                let team = crate::ext::ext_get(candidate, INITIAL_TEAM).ok_or_else(out_of_order)?;
                for character in team.as_array().ok_or_else(out_of_order)? {
                    let id = character["instId"].as_i64().ok_or_else(out_of_order)?;
                    current["troop"]["chars"][id.to_string()] = character.clone();
                }
                crate::ext::ext_remove(candidate, INITIAL_TEAM)?;
            }
            _ => return Err(out_of_order()),
        }
        candidate.save_part("player", player)?;
        candidate.save_part("inventory", &current["inventory"])?;
        candidate.save_part("troop", &current["troop"])?;
        Ok(true)
    })
}

pub(in crate::rlv2) fn choose_support(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    mut current: Value,
    choice: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<SelectChoiceOutcome> {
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
        .pop().or_internal("古堡开局支援收藏品池为空")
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
            let max = population["max"].i64_or_zero();
            let used = population["cost"].i64_or_zero();
            RuleError::reject_if(max <= used, "希望不足")?;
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
        RunRewards::new(pkg, THEME, detail, now).item(state, &mut player, &mut current, &item)?
    };
    state.save_part("player", player)?;
    state.save_part("inventory", current["inventory"].take())?;
    Ok(SelectChoiceOutcome {
        items: vec![item],
        push_messages,
    })
}

fn challenge_task<'a>(challenge: &Record<'a>) -> Option<Record<'a>> {
    challenge.dict_record("ChallengeTasks", challenge.str("DefaultTaskId")?)
}

fn challenge_target(task: &Record<'_>) -> Option<i64> {
    task.list("CompletionParams")?
        .str(0)?
        .parse::<i64>()
        .ok()
        .filter(|target| *target > 0)
}

pub(in crate::rlv2) fn opening_mission(detail: &Record<'_>, id: &str) -> Option<Value> {
    let task = challenge_task(&detail.dict_record("Challenges", id)?)?;
    Some(json!([{"tmpl":task.str("CompletionClass")?,"progress":[0,challenge_target(&task)?]}]))
}

pub(in crate::rlv2) fn challenge_progress<'a>(
    state: &mut PlayerState,
    challenge: &Record<'a>,
    player: &Value,
) -> Option<(&'a str, i64, i64)> {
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
    let kind = task.str("CompletionClass")?;
    let progress = match (kind, params.str(1)) {
        ("NODE_ENTER", _) => sum(state, "visitedNodeTypes"),
        ("ZONE_ENTER", _) => player["cursor"]["zone"].i64_or_zero(),
        ("ITEM_COST", Some("GOLD")) => count(state, "goldSpent"),
        ("CHAR_RECRUIT", _) => sum(state, "recruitedProfessions"),
        ("ITEM_GET", Some("GOLD")) => count(state, "goldGained"),
        ("ITEM_GET", Some("POPULATION")) => count(state, "hopeGained"),
        ("ITEM_GET", Some("RELIC")) => count(state, "gainedRelics"),
        ("ENEMY_ESCAPE", _) => count(state, "enemyEscapes"),
        _ => return None,
    };
    Some((kind, progress.min(target), target))
}

pub(in crate::rlv2) fn refresh_mission(state: &mut PlayerState, pkg: &Package, player: &mut Value) {
    let game = some_or!(state.run_part("game"), return);
    if game["theme"] != THEME || game["mode"] != "CHALLENGE" {
        return;
    }
    let id = some_or!(game["predefined"].as_str(), return);
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let challenge = some_or!(detail.dict_record("Challenges", id), return);
    if let Some((kind, current, target)) = challenge_progress(state, &challenge, player) {
        player["innerMission"] = json!([{"tmpl":kind,"progress":[current,target]}]);
    }
}

pub(in crate::rlv2) fn recruit(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    member: &Value,
    cost: i64,
    upgraded: bool,
    assist: bool,
    temporary: bool,
) {
    run_counter_add(state, &["hopeSpent"], cost);
    if upgraded {
        run_counter_add(state, &["upgradedChars"], 1);
    } else {
        let counter = if assist { "assistRecruits" } else { "hiredChars" };
        run_counter_add(state, &[counter], 1);
        if temporary {
            run_counter_add(state, &["tempRecruits"], 1);
        }
        if let Some(profession) = common::member_profession(pkg, member) {
            run_counter_add(state, &["recruitedProfessions", &profession], 1);
        }
    }
    refresh_mission(state, pkg, player);
}
