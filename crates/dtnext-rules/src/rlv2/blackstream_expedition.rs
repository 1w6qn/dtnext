//! 黑流树海「先行一步」：派遣、下一层归队、确认已读。
use super::*;

use super::blackstream_story::{self as story, BEACON, PACT};

const THEME: &str = "rogue_6";
const NORMAL: i64 = 0;
const ENDING: i64 = 6;

pub fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    if current.pointer("/game/theme").and_then(Value::as_str) == Some(super::sami_story::THEME) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, super::sami_story::THEME)
            .ok_or_else(|| RuleError::internal("萨米主题缺失"))?;
        return super::sami_story::expedition_choice(state, &detail, current, choice, leave);
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_5") {
        let mut candidate = state.fork();
        super::jiyuan::expedition_choice(&mut candidate, pkg, current, choice, leave)?;
        *state = candidate;
        return Ok(());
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
            .is_none_or(|ch| ch["type"].as_str() == Some(super::mercenary::STATE))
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
                super::choice::pinned_scene_content(&detail, &current, &current["player"], scene);
        }
    }
    player["state"] = json!(if pending.is_empty() {
        "WAIT_MOVE"
    } else {
        "PENDING"
    });
    if super::blackstream::after_action(state, pkg, now, &mut current, &mut player)? {
        state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(super) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &Package,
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
    if ending && !super::blackstream::has_relic(current, BEACON) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME).ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        pushes.extend(super::blackstream_relics::gain(state, pkg, &detail, current, player, BEACON, now)?);
        rewards.push(json!({"id":BEACON,"count":1,"instId":""}));
        if !super::blackstream::has_relic(current, PACT) {
            pushes.extend(story::notify_ending(player, "ro6_ending_3"));
        }
    }
    let unlocked = super::development::run_unlocked(state);
    if buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_33") {
        if let Some(id) = scrap::random_id(
            pkg,
            |kind| kind == scrap::Kind::Move,
            now,
            &format!("scout|{inst}"),
        ) {
            scrap::gain(state, pkg, current, &id, now)?;
            rewards.push(json!({"id":id,"count":1,"instId":""}));
        }
    }
    let mut upgraded = false;
    if !ending {
        let operator = &mut current["troop"]["chars"][&inst];
        if operator["upgradeLimited"].as_bool() == Some(true) {
            if let Some(owned) = super::recruit::owned_operator(state, operator)
                .filter(|owned| owned["evolvePhase"].as_i64() == Some(2))
            {
                for key in ["evolvePhase", "level", "exp"] {
                    operator[key] = owned[key].clone();
                }
                operator["upgradeLimited"] = json!(false);
                operator["upgradePhase"] = json!(1);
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

pub fn confirm_expedition_return(state: &mut PlayerState, pkg: &Package, _now: i64) -> Result<(), RuleError> {
    if current_theme(state).as_deref() == Some(super::sami_story::THEME) {
        return super::sami_story::confirm_expedition_return(state, pkg);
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
