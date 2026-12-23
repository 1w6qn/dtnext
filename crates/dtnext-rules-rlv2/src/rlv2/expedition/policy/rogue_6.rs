//! Blackstream: the branch determines return behavior, and arrival pays immediately.
use crate::rlv2::common::RunSection;
use crate::rlv2::{
    choice,
    common::RunState,
    content::RogueTables,
    development::{self, effects::{self as native_growth, Effect as Growth}},
    economy::{NativeResource, RunRewards},
    has_relic, mercenary, push, recruit,
    rogue_6_mechanics as mechanics, rogue_6_relics as relics,
    rogue_6_story::{self as story, PACT},
    run_counter_add, scrap,
};
use dtnext_rules_core::prelude::*;

const THEME: &str = "rogue_6";
const NORMAL: i64 = 0;
const ENDING: i64 = 6;

pub(super) fn select(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut player = current["player"].clone();
    let pending = player
        .get_mut("pending").and_then(Value::as_array_mut).or_bad_request("没有待处理的先行一步")?;
    let expedition = pending
        .first()
        .and_then(|event| event.pointer("/content/expedition")).or_bad_request("没有待处理的先行一步")?;
    let choice_id = expedition.field_str("_choiceId")
        .unwrap_or_default();
    let order = match choice_id {
        "choice_ro6_scout_1" => NORMAL,
        "choice_ro6_scout_3" if story::base_routes_unlocked(state, &current) => ENDING,
        _ => return Err(RuleError::bad_request("当前没有可派遣的黑流树海节点")),
    };
    RuleError::reject_if(!leave && choice.is_none_or(str::is_empty), "请选择一名本局干员")?;
    if let Some(inst) = choice.filter(|_| !leave) {
        let troop = &mut current["troop"];
        if troop["chars"]
            .get(inst)
            .is_none_or(|ch| ch["type"].as_str() == Some(mercenary::STATE))
            || troop.field_array("expedition")
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("该干员无法派遣或已有干员在外探索"));
        }
        troop["expedition"] = json!([inst]);
        troop["expeditionDetails"][inst] = json!(order);
        state.save_part(RunSection::Troop, &*troop)?;
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.remove(0);
    if let Some(event) = pending
        .first_mut()
        .filter(|event| event["content"]["scene"]["id"].as_str() == Some("scene_ro6_scout_enter"))
    {
        if !leave {
            let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
            let scene = if order == ENDING {
                "scene_ro6_scout_3"
            } else {
                "scene_ro6_scout_2"
            };
            event["content"]["scene"] =
                choice::pinned_scene_content(crate::rlv2::catalog::loaded(pkg)?.menus(), &detail, &current, &current["player"], scene)?;
        }
    }
    player["state"] = json!(if pending.is_empty() {
        "WAIT_MOVE"
    } else {
        "PENDING"
    });
    let mut pushes = Vec::new();
    if mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
        state.save_part(RunSection::Map, current["map"].take())?;
        state.save_part(RunSection::Module, current["module"].take())?;
    }
    state.save_part(RunSection::Player, player)?;
    Ok(pushes)
}

/// Blackstream pays as the new floor is entered; confirm only dismisses the receipt.
pub(super) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let Some(inst) = current
        .pointer("/troop/expedition/0")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(Vec::new());
    };
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let hope = NativeResource::Hope.require(&detail)?;
    let mut pushes = RunRewards::new(pkg, THEME, &detail, now).give(state, player, current, hope, 2)?;
    let mut rewards = vec![json!({"id":hope,"count":2,"instId":""})];
    let ending = current["troop"]["expeditionDetails"][&inst].as_i64() == Some(ENDING);
    if let Some(beacon) = story::expedition_ending_relic(pkg)
        .filter(|_| ending && !story::has_expedition_ending_relic(pkg, current))
    {
        pushes.extend(relics::gain(state, pkg, &detail, current, player, beacon, now)?);
        rewards.push(json!({"id":beacon,"count":1,"instId":""}));
        if !has_relic(current, PACT) {
            pushes.extend(story::notify_ending(player, "ro6_ending_3"));
        }
    }
    let unlocked = development::run_unlocked(state);
    if native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::ReturnScrap, None) > 0 {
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
            if let Some(owned) = recruit::upgrade_source(state, pkg, operator)
                .filter(|owned| owned["evolvePhase"].as_i64() == Some(2))
            {
                recruit::project_direct_upgrade(&owned, operator);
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
    state.save_part(RunSection::Troop, &*troop)?;
    state.save_part(RunSection::Inventory, &current["inventory"])?;
    Ok(pushes)
}
