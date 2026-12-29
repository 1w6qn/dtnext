use dtnext_rules_core::prelude::*;
use crate::battle_reward::RunRewards;
use crate::opening::sync_months;
use crate::runtime::pending::PendingQueue;
use crate::*;

const THEME: &str = "rogue_1";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const LAST_SUPPORT: &[&str] = &["rlv2", "progress", THEME, "lastSupport"];
const PLAYED: &[&str] = &["rlv2", "progress", THEME, "playedNormal"];
const INITIAL_TEAM: &[&str] = &["rlv2", "run", "phantomInitialTeam"];
const RANDOM_GROUP: &str = "recruit_group_random";
const INITIAL_NORMAL_MAX: i64 = 3;

fn out_of_order() -> RuleError {
    RuleError::bad_request("请先完成当前古堡开局步骤")
}

fn highest_clear(state: &mut PlayerState, outer: &Value) -> Option<i64> {
    common::completed_grade(outer, "ro_ending_", &ExplorationCounts::load(state, THEME))
        .filter(|grade| *grade >= 0)
}

fn played_normal(state: &mut PlayerState, outer: &Value) -> bool {
    crate::ext::ext_get_i64(state, PLAYED) == Some(1)
        || ExplorationCounts::load(state, THEME).played_normal()
        || outer["record"]["stageCnt"].as_object()
            .is_some_and(|rows| !rows.is_empty())
        || outer["bp"]["point"].i64_or_zero()
            > 0
}

pub(crate) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    let outer = state.get(OUTER).unwrap_or_default();
    pkg.rogue_topic(THEME).or_internal("古堡主题内容缺失")?;
    let cooldown_field = if mode == "MONTH_TEAM" {
        "MonthModeReOpenCoolDown"
    } else {
        "OrdiModeReOpenCoolDown"
    };
    let cooldown = pkg.rogue_root()
        .and_then(|root| root.table("Constant")).or_internal("集成战略常量缺失")?
        .require_i64(cooldown_field)?;
    let previous = outer["record"]["last"].i64_or_zero();
    RuleError::reject_if(previous > 0 && now < previous.saturating_add(cooldown), "古堡尚在重新开局冷却中")?;
    let id = args.predefined_id.as_deref().unwrap_or_default();
    let grade = args.mode_grade;
    match mode {
        "EASY" if id.is_empty() && grade == 0 => Ok(()),
        "NORMAL" if id.is_empty() => {
            let enabled = grade <= INITIAL_NORMAL_MAX || common::normal_available(&outer, grade, highest_clear(state, &outer));
            RuleError::reject_if(!enabled, "请先通关相应难度的正式调查")
        }
        "MONTH_TEAM" if grade == 0 && played_normal(state, &outer) => {
            let row = detail.dict_record("MonthSquad", id).or_bad_request("未知月度小队")?;
            RuleError::reject_if(!monthly::month_available(pkg, THEME, &row, now), "该月度小队尚未开放")
        }
        "CHALLENGE"
            if grade == 0
                && common::enrollment_open(detail, Some("rogue_1_enroll_1"), now)
                && (highest_clear(state, &outer).is_some()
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

pub(crate) fn sync_initial_access(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if state.object_len(OUTER).is_some_and(|len| len > 0)
        || !common::topic_open(state, pkg, THEME, now)
        || dtnext_rules_core::gamedata::feature_flag(pkg, "IsRoguelikeTopicFuncEnabled") == Some(false)
    {
        return Ok(());
    }
    let Some(detail) = pkg.rogue_detail(THEME) else { return Ok(()) };
    let Some(init) = find_init_row(&detail, "NORMAL", 0, None) else { return Ok(()) };
    if !common::difficulty_open(&detail, "NORMAL", 0, now) {
        return Ok(());
    }
    ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    let mut outer = state.get(OUTER).or_internal("古堡主题初始化失败")?;
    for (mode, highest) in [("EASY", 0), ("NORMAL", INITIAL_NORMAL_MAX)] {
        for (grade, row) in common::mode_grades(&detail, mode) {
            if !common::enrollment_open(&detail, row.str("EnrollId"), now)
                || find_init_row(&detail, mode, grade, None).is_none()
            {
                continue;
            }
            outer["collect"]["mode"][mode] = json!({"state":1,"progress":null});
            common::sync_grade(&mut outer, mode, grade, i64::from(grade <= highest));
        }
    }
    for group in recruit_groups(&init, false) {
        outer["collect"]["recruitSet"][group] = json!({"state":1,"progress":null});
    }
    common::sync_random_group(&mut outer, false);
    sync_modes(state, pkg, &mut outer, now);
    state.set_value(OUTER, outer)?;
    Ok(())
}

pub(crate) fn sync_modes(state: &mut PlayerState, pkg: &Package, outer: &mut Value, now: i64) {
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let clear = highest_clear(state, outer);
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
        sync_months(outer, &detail, |row| monthly::month_available(pkg, THEME, row, now));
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

fn random_curse(detail: &Record<'_>, kind: &str, rng: &mut SeededRng) -> RuleResult<String> {
    let mut ids: Vec<_> = dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id, row)| {
        let name = row.str("Name")?;
        (row.enum_name("SubType", "enum__Torappu_RoguelikeGameItemSubType") == Some("CURSE")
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
    let policy = &crate::catalog::loaded(pkg)?.table("rogue_1.opening")["positiveRarities"];
    let ids = dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id,row)| {
        let rarity = row.i64("Rarity")?;
        (content::item_type_name(&row) == Some("RELIC")
            && policy.as_array()?.iter().any(|r|r.as_i64()==Some(rarity))
            && row.i64("SubType") == Some(0) && row.nonempty_str("UnlockCondDesc").is_none()
            && !id.starts_with("rogue_1_relic_sp")).then_some(id)
    }).collect();
    super::battle::draw(rng,ids).map(str::to_owned).or_bad_request("古堡正面收藏品池无可用候选")
}

fn mode_relics(pkg:&Package, detail:&Record<'_>, game:&Value, rng:&mut SeededRng) -> RuleResult<Vec<String>> {
    let mode=game["mode"].str_or_empty();
    let id=game["predefined"].str_or_empty();
    let grade=game["modeGrade"].i64_or_zero();
    let effects=crate::difficulty_effects::at(pkg,THEME,mode,grade);
    let mut items=Vec::new();
    if mode=="MONTH_TEAM" {
        let monthly=&crate::catalog::loaded(pkg)?.table("rogue_1.opening")["monthly"];
        let relic=monthly.get(id).and_then(Value::as_str).or_bad_request("没有该月度小队的开局藏品配置")?;
        if detail.dict_record("Relics",relic).is_none() {return Err(RuleError::bad_request("月度小队的开局藏品不在当前包中"));}
        items.push(relic.to_owned());
    } else if mode=="EASY" {
        items.push(effects.opening_relic().map(str::to_owned).or_bad_request("原包未指明古堡观光的支援藏品")?);
    } else if mode=="CHALLENGE" {
        let holdings = crate::opening::challenge_holdings(pkg, detail, THEME, id)?;
        items.extend(holdings.items);
        if holdings.random_negative {
            items.push(random_curse(detail, "normal", rng)?);
        }
    } else if mode=="NORMAL" {
        let category=if effects.enabled("start.reforged") { Some("reforged") }
            else if effects.enabled("start.negative") { Some("normal") }
            else if effects.enabled("start.manuscript") { Some("manuscript") } else { None };
        if let Some(category)=category {
            items.push(random_curse(detail,category,rng)?);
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
            .find_map(|line| crate::difficulty_effects::number_after(line,"以","名精英干员开始探索"));
        let Some(count) = requested else { return Ok(Vec::new()); };
        let team=crate::catalog::loaded(pkg)?.table("rogue_1.opening")["predefinedTeams"].get(id)
            .and_then(Value::as_array).or_bad_request("古堡调查缺少初始精英干员名单")?;
        let unique=team.iter().filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>();
        RuleError::reject_if(count<=0 || count as usize!=team.len() || team.len()!=unique.len(),
            "古堡调查的初始名单与原包指定的人数不一致")?;
        return team.iter().enumerate().map(|(index,v)| {
            let id=v.as_str().or_internal("初始精英干员缺少 ID")?;
            let _native=pkg.rogue_root().and_then(|root| root.table("Constant")?.dict_record("PredefinedChars",id))
                .or_bad_request("初始精英干员不在当前包的预设表")?;
            crate::starting_character::build(
                pkg, THEME, crate::starting_character::Member { id, template: None },
                index as i64 + 1, "FREE", false,
            )
        }).collect();
    };
    members.records().enumerate().map(|(index, row)| {
        let member = crate::starting_character::Member::from_month(row)
            .or_internal("月度小队干员 ID 缺失")?;
        crate::starting_character::build(pkg, THEME, member, index as i64 + 1, "MONTHLY", false)
    }).collect()
}

pub(crate) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    init: &Record<'_>,
    game: &mut Value,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    let outer = state.get(OUTER).unwrap_or_default();
    let normal = matches!(game["mode"].as_str(), Some("NORMAL" | "EASY"));
    let support = normal
        && crate::ext::ext_get_i64(state, LAST_SUPPORT)
            .map_or_else(|| has_reached_zone3(&outer["record"]), |flag| flag > 0);
    game["outer"] = json!({"support":support});
    let root = crate::random::run_seed(state, &json!({"game": game}));
    let mut rng = SeededRng::new(seed(root as i64, THEME, "opening"));
    let mut events = OpeningEvents::default();
    events.mode_relics(&mode_relics(pkg, detail, game, &mut rng)?);
    let team = predefined_team(pkg, detail, game)?;
    if !team.is_empty() {
        let previews: Vec<_> = team
            .iter()
            .map(|ch| {
                json!({
                    "charId":ch["charId"],"tmplId":ch["currentTmpl"],"uniEquipIdOfChar":ch["currentEquip"],"type":ch["type"],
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
        let choices = startbuff_choices(pkg, THEME, detail, root as i64, pool_config)?;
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

pub(crate) fn finish_initial_event(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<bool> {
    let mut current = state.get(&["rlv2", "current"]).ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    if player["state"] != "INIT" || !player["pending"].is_array() {
        return Err(out_of_order());
    }
    let mut pending = PendingQueue::take(&mut player);
    let event = some_or!(pending.front(), return Ok(false));
    if event["type"] == "GAME_INIT_RECRUIT" {
        return recruit::initial_tickets_processed(std::slice::from_ref(event), &current)
            .then_some(false)
            .ok_or_else(out_of_order);
    }
    let event = pending.remove_at(0);
    pending.install(&mut player);
    match event["type"].as_str() {
        Some("GAME_INIT_MODE_RELIC") => {
            crate::opening::grant_mode_relics(
                state, pkg, now, THEME, &mut current, &mut player, &event,
            )?;
        }
        Some("GAME_INIT_TEAM") => {
            let team = crate::ext::ext_get(state, INITIAL_TEAM).ok_or_else(out_of_order)?;
            for character in team.as_array().ok_or_else(out_of_order)? {
                let id = character["instId"].as_i64().ok_or_else(out_of_order)?;
                current["troop"]["chars"][id.to_string()] = character.clone();
            }
            crate::ext::ext_remove(state, INITIAL_TEAM)?;
        }
        _ => return Err(out_of_order()),
    }
    state.save_part("player", player)?;
    state.save_part("inventory", &current["inventory"])?;
    state.save_part("troop", &current["troop"])?;
    Ok(true)
}

pub(crate) fn choose_support(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    mut current: Value,
    choice: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<SelectChoiceOutcome> {
    let mut player = current["player"].clone();
    let mut pending = PendingQueue::take(&mut player);
    let offered = pending.front().is_some_and(|head| {
        head["type"] == "GAME_INIT_SUPPORT"
            && head["content"]["initSupport"]["scene"]["choices"][choice].as_i64() == Some(1)
    });
    if !offered {
        return Err(out_of_order());
    }
    pending.remove_at(0);
    pending.install(&mut player);
    let mut draw = || {
        let pool = crate::archive::relics::pool(state, detail, &current, THEME);
        pick_pool_n(
            random::keyed(state, &current, "castle-support", choice),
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
    let push_messages = if crate::economy::NativeResource::Hp.id(detail) == Some(id.as_str()) {
        apply_resource_gain(&mut player["property"], detail, &id, count);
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

fn challenge_task<'a>(challenge: &Record<'a>) -> Option<common::ChallengeTask<'a>> {
    common::ChallengeTask::read(&common::default_task(challenge)?).filter(|task| task.target > 0)
}

pub(crate) fn opening_mission(detail: &Record<'_>, id: &str) -> Option<Value> {
    let task = challenge_task(&detail.dict_record("Challenges", id)?)?;
    Some(task.single_mission(0))
}

pub(crate) fn challenge_progress<'a>(
    state: &mut PlayerState,
    challenge: &Record<'a>,
    player: &Value,
) -> Option<(common::ChallengeTask<'a>, i64)> {
    let task = challenge_task(challenge)?;
    let sum = |state: &mut PlayerState, key| {
        common::run_counts(state, key, task.param.split(',')).sum::<i64>()
    };
    let progress = match (task.kind, task.param) {
        ("NODE_ENTER", _) => sum(state, "visitedNodeTypes"),
        ("ZONE_ENTER", _) => player["cursor"]["zone"].i64_or_zero(),
        ("CHAR_RECRUIT", _) => sum(state, "recruitedProfessions"),
        ("ITEM_GET", "POPULATION") => common::run_count(state, "hopeGained"),
        ("ITEM_GET", "RELIC") => common::run_count(state, "gainedRelics"),
        _ => task.basic_count(state)?,
    }.min(task.target);
    Some((task, progress))
}

pub(crate) fn refresh_mission(state: &mut PlayerState, pkg: &Package, player: &mut Value) {
    let game = some_or!(state.run_part("game"), return);
    if game["theme"] != THEME || game["mode"] != "CHALLENGE" {
        return;
    }
    let id = some_or!(game["predefined"].as_str(), return);
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let challenge = some_or!(detail.dict_record("Challenges", id), return);
    if let Some((task, current)) = challenge_progress(state, &challenge, player) {
        player["innerMission"] = task.single_mission(current);
    }
}

pub(crate) fn recruit(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    member: &Value,
) {
    if member["isUpgrade"] != true {
        if let Some(profession) = common::member_profession(pkg, member) {
            run_counter_add(state, &["recruitedProfessions", &profession], 1);
        }
    }
    refresh_mission(state, pkg, player);
}
