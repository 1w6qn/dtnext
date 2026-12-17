//! 「先行一步」协议入口、萨卡兹和黑流树海的派遣与归队。
use super::super::*;

use super::super::blackstream_story::{self as story, BEACON, PACT};

const THEME: &str = "rogue_6";
const NORMAL: i64 = 0;
const ENDING: i64 = 6;
const SARKAZ: &str = super::super::sarkaz_mechanics::THEME;

pub fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    if current["game"]["theme"].as_str() == Some("rogue_2") {
        return super::super::caerula_events::dispatch(state, pkg, current, choice, leave).map(|()| Vec::new());
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some(super::super::sami_story::THEME) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, super::super::sami_story::THEME)
            .ok_or_else(|| RuleError::internal("萨米主题缺失"))?;
        return super::super::sami_story::expedition_choice(state, &detail, current, choice, leave).map(|()| Vec::new());
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_5") {
        let mut candidate = state.fork();
        super::super::jiyuan_mechanics::expedition_choice(&mut candidate, pkg, current, choice, leave)?;
        *state = candidate;
        return Ok(Vec::new());
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some(SARKAZ) {
        let mut candidate = state.fork();
        sarkaz_dispatch(&mut candidate, pkg, &mut current, choice, leave)?;
        *state = candidate;
        return Ok(Vec::new());
    }
    if current.pointer("/game/theme").and_then(Value::as_str) != Some(THEME) {
        return Err(RuleError::bad_request("当前主题尚不支持先行一步"));
    }
    let mut player = current["player"].clone();
    let pending = player
        .get_mut("pending")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let expedition = pending
        .first()
        .and_then(|event| event.pointer("/content/expedition"))
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let choice_id = expedition
        .get("_choiceId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let order = match choice_id {
        "choice_ro6_scout_1" => NORMAL,
        "choice_ro6_scout_3" if story::base_routes_unlocked(state, &current) => ENDING,
        _ => return Err(RuleError::bad_request("当前没有可派遣的黑流树海节点")),
    };
    if !leave && choice.is_none_or(str::is_empty) {
        return Err(RuleError::bad_request("请选择一名本局干员"));
    }
    if let Some(inst) = choice.filter(|_| !leave) {
        let troop = &mut current["troop"];
        if troop["chars"]
            .get(inst)
            .is_none_or(|ch| ch["type"].as_str() == Some(super::super::mercenary::STATE))
            || troop
                .get("expedition")
                .and_then(Value::as_array)
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("该干员无法派遣或已有干员在外探索"));
        }
        troop["expedition"] = json!([inst]);
        troop["expeditionDetails"][inst] = json!(order);
        state.set_value(&["rlv2", "current", "troop"], troop.clone())?;
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.remove(0);
    if let Some(event) = pending
        .first_mut()
        .filter(|event| event["content"]["scene"]["id"].as_str() == Some("scene_ro6_scout_enter"))
    {
        if !leave {
            let detail = pkg
                .record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
            let scene = if order == ENDING {
                "scene_ro6_scout_3"
            } else {
                "scene_ro6_scout_2"
            };
            event["content"]["scene"] =
                super::super::choice::pinned_scene_content(&detail, &current, &current["player"], scene);
        }
    }
    player["state"] = json!(if pending.is_empty() {
        "WAIT_MOVE"
    } else {
        "PENDING"
    });
    let mut pushes = Vec::new();
    if super::super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
        state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(pushes)
}

fn sarkaz_dispatch(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let mut pending = current["player"]["pending"].as_array().cloned()
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let origin = pending.first()
        .filter(|event| event["type"].as_str() == Some("EXPEDITION"))
        .and_then(|event| event.pointer("/content/expedition"))
        .filter(|event| event["_choiceId"].as_str() == Some("choice_ro4_scout_1"))
        .and_then(|event| event["_originEventIndex"].as_str())
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let origin_position = pending.iter().position(|event| {
        event["index"].as_str() == Some(origin) && event["content"]["scene"]["id"].as_str() == Some("scene_ro4_scout_enter")
    }).ok_or_else(|| RuleError::internal("先行一步续幕缺失"))?;
    if let Some(inst) = choice.filter(|inst| !leave && !inst.is_empty()) {
        if current["troop"]["chars"].get(inst).is_none() {
            return Err(RuleError::bad_request("请选择本局已招募干员"));
        }
        let troop = &mut current["troop"];
        let expedition = troop["expedition"].as_array_mut()
            .ok_or_else(|| RuleError::internal("先行一步队列无效"))?;
        if expedition.iter().any(|operator| operator.as_str() == Some(inst)) {
            return Err(RuleError::bad_request("该干员已经派遣"));
        }
        expedition.push(json!(inst));
        troop["expeditionDetails"][inst] = json!(NORMAL);
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, SARKAZ)
            .ok_or_else(|| RuleError::internal("萨卡兹内容包缺失"))?;
        pending[origin_position]["content"]["scene"] = super::super::choice::pinned_scene_content(
            &detail, current, &current["player"], "scene_ro4_scout_2",
        );
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.remove(0);
    current["player"]["pending"] = json!(pending);
    super::super::sarkaz_mechanics::write_current(state, current.take())
}

pub(in crate::rlv2) fn prepare_sarkaz_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> Result<(), RuleError> {
    if current["troop"]["hasExpeditionReturn"].as_bool() == Some(true) {
        return Ok(());
    }
    let Some(expedition) = current["troop"]["expedition"].as_array().filter(|rows| !rows.is_empty()) else {
        return Ok(());
    };
    let unlocked = state.get(&["rlv2", "outer", SARKAZ, "buff", "unlocked"]);
    let idea = buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_23");
    let gold = super::super::blackstream_mechanics::has_relic(current, "rogue_4_relic_explore_10");
    let mut operators = Vec::new();
    let mut rewards = Vec::new();
    for inst in expedition.iter().filter_map(Value::as_str) {
        let operator = &current["troop"]["chars"][inst];
        let upgraded = operator["upgradeLimited"].as_bool() == Some(true)
            && super::super::recruit::upgrade_source(state, pkg, operator)
                .is_some_and(|owned| owned["evolvePhase"].as_i64() == Some(2));
        operators.push(json!({"instId":inst,"isUpgrade":upgraded,"isCure":false}));
        rewards.push(json!({"id":"rogue_4_population","count":2,"instId":inst}));
        if idea { rewards.push(json!({"id":super::super::sarkaz_mechanics::IDEA,"count":1,"instId":inst})); }
        if gold { rewards.push(json!({"id":"rogue_4_gold","count":5,"instId":inst})); }
    }
    current["troop"]["expeditionReturn"] = json!({"char":operators,"rewards":rewards});
    current["troop"]["hasExpeditionReturn"] = json!(true);
    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    Ok(())
}

fn confirm_sarkaz_return(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let mut current = super::super::sarkaz_mechanics::current(state)?;
    if current["troop"]["hasExpeditionReturn"].as_bool() != Some(true) {
        return Ok(());
    }
    let returned = current["troop"]["expeditionReturn"].take();
    for operator in returned["char"].as_array().into_iter().flatten() {
        let Some(inst) = operator["instId"].as_str() else { continue; };
        let Some(entry) = current["troop"]["chars"].get_mut(inst) else { continue; };
        if let Some(owned) = super::super::recruit::upgrade_source(state, pkg, entry).filter(|owned| {
            operator["isUpgrade"].as_bool() == Some(true) && owned["evolvePhase"].as_i64() == Some(2)
        }) {
            super::super::recruit::project_direct_upgrade(&owned, entry);
            run_counter_add(state, &["upgradeChar"], 1);
        }
    }
    for reward in returned["rewards"].as_array().into_iter().flatten() {
        let Some(id) = reward["id"].as_str() else { continue; };
        let count = reward["count"].as_i64().unwrap_or(0);
        if id == super::super::sarkaz_mechanics::IDEA {
            for _ in 0..count {
                super::super::sarkaz_mechanics::add_fragment(state, pkg, &mut current, id, now)?;
            }
        } else {
            apply_resource_gain(&mut current["player"]["property"], id, count);
        }
    }
    current["troop"]["expedition"] = json!([]);
    current["troop"]["hasExpeditionReturn"] = json!(false);
    if let Some(troop) = current["troop"].as_object_mut() {
        troop.remove("expeditionDetails");
    }
    state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails"])?;
    super::super::sarkaz_mechanics::update_troop_weights(pkg, &mut current);
    super::super::sarkaz_mechanics::write_current(state, current)
}

pub(in crate::rlv2) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let Some(inst) = current
        .pointer("/troop/expedition/0")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(Vec::new());
    };
    let mut pushes = Vec::new();
    let mut rewards = vec![json!({"id":"rogue_6_population","count":2,"instId":""})];
    let hope = player
        .pointer("/property/population/max")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    player["property"]["population"]["max"] = json!(hope.saturating_add(2));
    run_counter_add(state, &["hopeGained"], 2);
    let ending = current["troop"]["expeditionDetails"][&inst].as_i64() == Some(ENDING);
    if ending && !super::super::blackstream_mechanics::has_relic(current, BEACON) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME).ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        pushes.extend(super::super::blackstream_relics::gain(state, pkg, &detail, current, player, BEACON, now)?);
        rewards.push(json!({"id":BEACON,"count":1,"instId":""}));
        if !super::super::blackstream_mechanics::has_relic(current, PACT) {
            pushes.extend(story::notify_ending(player, "ro6_ending_3"));
        }
    }
    let unlocked = super::super::development::run_unlocked(state);
    if buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_33") {
        if let Some(id) = scrap::random_id(
            pkg,
            |kind| kind == scrap::Kind::Move,
            now,
            &format!("scout|{inst}"),
        ) {
            pushes.extend(scrap::gain(state, pkg, current, &id, now)?.into_iter()
                .filter(|message| message["path"] == push::SCRAP_LIMIT));
            rewards.push(json!({"id":id,"count":1,"instId":""}));
        }
    }
    let mut upgraded = false;
    if !ending {
        let operator = &mut current["troop"]["chars"][&inst];
        if operator["upgradeLimited"].as_bool() == Some(true) {
            if let Some(owned) = super::super::recruit::upgrade_source(state, pkg, operator)
                .filter(|owned| owned["evolvePhase"].as_i64() == Some(2))
            {
                super::super::recruit::project_direct_upgrade(&owned, operator);
                run_counter_add(state, &["upgradeChar"], 1);
                upgraded = true;
            }
        }
    }
    let troop = &mut current["troop"];
    troop["expedition"] = json!([]);
    troop["expeditionDetails"] = json!({});
    state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails", &inst])?;
    troop["expeditionReturn"] = json!({"charList":[{"instId":inst,"isUpgrade":upgraded,"isCure":false,"isCandle":false}],"rewards":rewards});
    troop["hasExpeditionReturn"] = json!(true);
    state.set_value(&["rlv2", "current", "troop"], troop.clone())?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    Ok(pushes)
}

pub fn confirm_expedition_return(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> Result<(), RuleError> {
    if current_theme(state).as_deref() == Some(SARKAZ) {
        let mut candidate = state.fork();
        confirm_sarkaz_return(&mut candidate, pkg, now)?;
        *state = candidate;
        return Ok(());
    }
    if current_theme(state).as_deref() == Some("rogue_2") {
        return super::super::caerula_events::confirm_return(state, pkg, now);
    }
    if current_theme(state).as_deref() == Some(super::super::sami_story::THEME) {
        return super::super::sami_story::confirm_expedition_return(state, pkg);
    }
    if !matches!(current_theme(state).as_deref(), Some("rogue_5" | THEME)) {
        return Err(RuleError::bad_request("当前主题尚不支持先行一步"));
    }
    if state
        .get(&["rlv2", "current", "troop", "hasExpeditionReturn"])
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        state.set_value(
            &["rlv2", "current", "troop", "expeditionReturn"],
            Value::Null,
        )?;
        state.set_value(
            &["rlv2", "current", "troop", "hasExpeditionReturn"],
            json!(false),
        )?;
    }
    Ok(())
}
