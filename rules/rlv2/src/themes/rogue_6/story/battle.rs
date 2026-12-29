use dtnext_rules_core::some_or;
use super::*;

fn explorer_constants(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module(THEME)?
        .table("GridZone")?
        .table("ModuleConsts")
}

fn event_units<'a>(constants: &Record<'a>, key: &str) -> Vec<&'a str> {
    dtnext_data::record::strings(constants.list(key)).collect()
}

pub(crate) fn battle_facts(pkg: &Package, report: &Value) -> ExplorerBattleFacts {
    let mut facts = ExplorerBattleFacts::default();
    let constants = some_or!(explorer_constants(pkg), return facts);
    let first = event_units(&constants, "ShadvrFirstDieTrapIds");
    let excavation = event_units(&constants, "ShadvrTrapIds");
    let died = constants.nonempty_str("ShadvrDieEventId");
    let exited = constants.nonempty_str("ShadvrAliveEventId");
    use crate::battle::facts::{extra_events, simple_event_key};
    for (key, value) in extra_events(report) {
        if !value.as_i64().is_some_and(|count| count > 0) {
            continue;
        }
        let (unit, event) = some_or!(simple_event_key(key), continue);
        if Some(event) == exited && excavation.contains(&unit) {
            facts.excavated = true;
        } else if Some(event) == died && first.contains(&unit) {
            facts.first_death.get_or_insert_with(|| (unit.to_owned(), event.to_owned()));
        } else if Some(event) == died && (excavation.contains(&unit) || unit == "trap_348_shadvr2") {
            facts.second_death = true;
        }
    }
    facts
}

pub(crate) fn battle_runes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    stage: &str,
    island: bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    if stage == "ro6_b_6" {
        for id in crate::ext::ext_object_keys(state, WEAKENINGS) {
            if let Some(buffs) = relic_buffs(pkg, THEME, &id) {
                out.extend(buffs.into_iter().map(RelicBuff::into_rune));
            }
        }
    }
    // 常驻收藏品效果由客户端读取 inventory；这里仅覆盖服务端掌握的探险者状态。
    let deaths = crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0);
    for (group, disable) in [
        ("shadvr", !island || deaths > 0),
        ("shadvr2", !island || deaths >= 2),
    ] {
        if disable && has_relic(current, PILGRIMAGE) {
            out.push(json!({"key":"level_hidden_group_disable","blackboard":[
                {"key":"key","value":0,"valueStr":group}
            ]}));
        }
    }
    out
}

pub(crate) fn after_battle(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    player: &mut Value,
    stage: &str,
    island: bool,
    victory: bool,
    facts: &ExplorerBattleFacts,
    now: i64,
) -> RuleResult<Vec<Value>> {
    if (!island && stage != ASH_PIT)
        || (facts.first_death.is_none() && !facts.second_death && !facts.excavated)
    {
        return Ok(Vec::new());
    }
    let constants = some_or!(explorer_constants(pkg), return Ok(Vec::new()));
    let mut current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
    if !has_relic(&current, PILGRIMAGE) || has_relic(&current, PACT) {
        return Ok(Vec::new());
    }
    let deaths = crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0);
    let mut pushes = Vec::new();
    if let Some((unit, event)) = facts.first_death.as_ref().filter(|_| deaths == 0) {
        crate::ext::ext_set_i64(state, EXPLORER, 1)?;
        pushes.push(push::message("rlv2BattleEventSimple", json!({
            "eventId": event,
            "unitId": unit,
        })));
    } else if deaths == 1 && has_relic(&current, OMEN)
        && (facts.first_death.is_some() || facts.second_death)
    {
        crate::ext::ext_set_i64(state, EXPLORER, 2)?;
    } else if stage == ASH_PIT
        && victory
        && facts.excavated
        && explorer_available(state, &current)
    {
        let id = constants.nonempty_str("ShadvrFinalRelicId").or_internal("探险者最终收藏品配置缺失")?;
        let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
        pushes.extend(crate::rogue_6_relics::gain(state, pkg, &detail, &mut current, player, id, now)?);
        state.save_part("inventory", current["inventory"].take())?;
        pushes.extend(notify_ending(player, "ro6_ending_4"));
        pushes.push(push::random_relic(id));
    }
    Ok(pushes)
}

pub(crate) fn extra_battle_reward(
    state: &mut PlayerState,
    detail: &Record<'_>,
    stage: &str,
    island: bool,
    battle_id: &str,
    rewards: &mut Vec<Value>,
) {
    let current = some_or!(state.get(&["rlv2", "current"]), return);
    let reward = if stage == AUTOPSY
        && expedition_ending_relic_from(detail).is_some_and(|id| has_relic(&current, id))
        && !has_relic(&current, "rogue_6_relic_final_5")
    {
        Some(("rogue_6_relic_final_5".to_string(), false))
    } else if island
        && stage.starts_with("ro6_n_")
        && stage.ends_with("_dlc1")
        && explorer_available(state, &current)
    {
        let pool: Vec<_> = crate::rogue_6_relics::random_pool(state, detail, &current)
            .into_iter()
            .filter(|id| !has_relic(&current, id))
            .collect();
        pick_n(
            crate::random::keyed(state, &current, "battle", &format!("excavated|{battle_id}")),
            &pool,
            1,
        )
        .pop()
        .map(|id| (id, true))
    } else {
        None
    };
    if let Some((id, excavated)) = reward {
        let mut group =
            json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]});
        if excavated {
            group["exDrop"] = json!(true);
            group["exDropSrc"] = json!("ADVENTURER_EXTRA");
        }
        rewards.push(group);
    }
}
