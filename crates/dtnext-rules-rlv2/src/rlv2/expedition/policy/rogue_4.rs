//! Sarkaz: preparation and payment are separate; the queued receipt pays on confirm.
use crate::rlv2::common::RunSection;
use crate::rlv2::{
    choice,
    content,
    economy::{NativeResource, RunRewards},
    common::RunState,
    content::RogueTables,
    development::effects::{self as native_growth, Effect as Growth},
    recruit,
    rogue_4_mechanics::{self as mechanics, THEME},
    run_counter_add,
};
use dtnext_rules_core::prelude::*;

const NORMAL: i64 = 0;

pub(super) fn select(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    _now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut pending = current["player"]["pending"].as_array().cloned()
        .or_bad_request("没有待处理的先行一步")?;
    let origin = pending.first()
        .filter(|event| event["type"].as_str() == Some("EXPEDITION"))
        .and_then(|event| event.pointer("/content/expedition"))
        .filter(|event| event["_choiceId"].as_str() == Some("choice_ro4_scout_1"))
        .and_then(|event| event["_originEventIndex"].as_str()).or_bad_request("没有待处理的先行一步")?;
    let origin_position = pending.iter().position(|event| {
        event["index"].as_str() == Some(origin) && event["content"]["scene"]["id"].as_str() == Some("scene_ro4_scout_enter")
    }).or_internal("先行一步续幕缺失")?;
    if let Some(inst) = choice.filter(|inst| !leave && !inst.is_empty()) {
        RuleError::reject_if(current["troop"]["chars"].get(inst).is_none(), "请选择本局已招募干员")?;
        let troop = &mut current["troop"];
        let expedition = troop["expedition"].as_array_mut().or_internal("先行一步队列无效")?;
        RuleError::reject_if(expedition.iter().any(|operator| operator.as_str() == Some(inst)), "该干员已经派遣")?;
        expedition.push(json!(inst));
        troop["expeditionDetails"][inst] = json!(NORMAL);
        let detail = pkg.rogue_detail(THEME).or_internal("萨卡兹内容包缺失")?;
        pending[origin_position]["content"]["scene"] = choice::pinned_scene_content(crate::rlv2::catalog::loaded(pkg)?.menus(),
            &detail, &current, &current["player"], "scene_ro4_scout_2",
        )?;
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.remove(0);
    current["player"]["pending"] = json!(pending);
    mechanics::write_current(state, current)?;
    Ok(Vec::new())
}

/// Only a deferred receipt is prepared when Sarkaz enters the new floor.
pub(super) fn prepare_deferred_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    if current["troop"]["hasExpeditionReturn"].as_bool() == Some(true) {
        return Ok(());
    }
    let Some(expedition) = current["troop"]["expedition"].as_array().filter(|rows| !rows.is_empty()) else {
        return Ok(());
    };
    let ideas = native_growth::run(state, pkg, THEME, Growth::Rogue4ReturnIdeas);
    let detail = pkg.rogue_detail(THEME).or_internal("萨卡兹内容包缺失")?;
    let hope = NativeResource::Hope.require(&detail)?;
    let mut extras = Vec::new();
    for effect in content::inventory_buffs(pkg, current, THEME, false)
        .filter(|effect| effect.key == "expedition_extra_random_reward")
    {
        let (Some(id), Some(min), Some(max)) = (effect.label_value("id"), effect.num("min"), effect.num("max")) else { continue };
        // Currently 财眼 is fixed (min == max). The table does not establish
        // probabilities for another future interval.
        if min == max && min.fract() == 0.0 && min > 0.0 && min < i64::MAX as f64
            && NativeResource::Gold.id(&detail) == Some(id)
        {
            extras.push((id.to_owned(), min as i64));
        }
    }
    let mut operators = Vec::new();
    let mut rewards = Vec::new();
    for inst in expedition.iter().filter_map(Value::as_str) {
        let operator = &current["troop"]["chars"][inst];
        let upgraded = operator["upgradeLimited"].as_bool() == Some(true)
            && recruit::upgrade_source(state, pkg, operator)
                .is_some_and(|owned| owned["evolvePhase"].as_i64() == Some(2));
        operators.push(json!({"instId":inst,"isUpgrade":upgraded,"isCure":false}));
        rewards.push(json!({"id":hope,"count":2,"instId":inst}));
        if ideas > 0 { rewards.push(json!({"id":mechanics::IDEA,"count":ideas,"instId":inst})); }
        rewards.extend(extras.iter().map(|(id, count)| json!({"id":id,"count":count,"instId":inst})));
    }
    current["troop"]["expeditionReturn"] = json!({"char":operators,"rewards":rewards});
    current["troop"]["hasExpeditionReturn"] = json!(true);
    state.save_part(RunSection::Troop, &current["troop"])?;
    Ok(())
}

/// Upgrade the returning operators and pay the prepared receipt on confirm.
pub(super) fn confirm(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
    let mut current = mechanics::current(state)?;
    if current["troop"]["hasExpeditionReturn"].as_bool() != Some(true) {
        return Ok(());
    }
    let returned = current["troop"]["expeditionReturn"].take();
    for operator in returned["char"].array_items() {
        let Some(inst) = operator["instId"].as_str() else { continue; };
        let Some(entry) = current["troop"]["chars"].get_mut(inst) else { continue; };
        if let Some(owned) = recruit::upgrade_source(state, pkg, entry).filter(|owned| {
            operator["isUpgrade"].as_bool() == Some(true) && owned["evolvePhase"].as_i64() == Some(2)
        }) {
            recruit::project_direct_upgrade(&owned, entry);
            run_counter_add(state, &["upgradeChar"], 1);
        }
    }
    let detail = pkg.rogue_detail(THEME).or_internal("萨卡兹内容包缺失")?;
    let grant = RunRewards::new(pkg, THEME, &detail, now);
    let mut player = current["player"].take();
    for reward in returned["rewards"].array_items() {
        let Some(id) = reward["id"].as_str() else { continue; };
        let count = reward["count"].i64_or_zero();
        if id == mechanics::IDEA {
            for _ in 0..count {
                mechanics::add_fragment(state, pkg, &mut current, id, now)?;
            }
        } else {
            grant.give(state, &mut player, &mut current, id, count)?;
        }
    }
    current["player"] = player;
    current["troop"]["expedition"] = json!([]);
    current["troop"]["hasExpeditionReturn"] = json!(false);
    if let Some(troop) = current["troop"].as_object_mut() {
        troop.remove("expeditionDetails");
    }
    state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails"])?;
    mechanics::update_troop_weights(state, pkg, &mut current);
    mechanics::write_current(state, current)
}
