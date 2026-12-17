//! 结局战斗只消费实际关卡和战报中的单位事件。
use super::*;

fn explorer_constants(pkg: &Package) -> Option<Record<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?
        .table("GridZone")?
        .table("ModuleConsts")
}

fn event_units<'a>(constants: &Record<'a>, key: &str) -> Vec<&'a str> {
    dtnext_data::record::strings(constants.list(key)).collect()
}

pub(in crate::rlv2) fn battle_facts(pkg: &Package, report: &Value) -> ExplorerBattleFacts {
    let mut facts = ExplorerBattleFacts::default();
    let Some(constants) = explorer_constants(pkg) else {
        return facts;
    };
    let first = event_units(&constants, "ShadvrFirstDieTrapIds");
    let excavation = event_units(&constants, "ShadvrTrapIds");
    let died = constants.str("ShadvrDieEventId").unwrap_or("killed");
    let exited = constants.str("ShadvrAliveEventId").unwrap_or("exit");
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = info
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v));
    let pairs = info
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])));
    for (key, value) in keyed.chain(pairs) {
        if !value.as_i64().is_some_and(|count| count > 0) {
            continue;
        }
        let Some((unit, event)) = key.strip_prefix("SIMPLE,").and_then(|s| s.split_once(','))
        else {
            continue;
        };
        if event == exited && excavation.contains(&unit) {
            facts.excavated = true;
        } else if event == died && first.contains(&unit) {
            facts.first_death.get_or_insert_with(|| (unit.to_owned(), event.to_owned()));
        } else if event == died && (excavation.contains(&unit) || unit == "trap_348_shadvr2") {
            facts.second_death = true;
        }
    }
    facts
}

pub(in crate::rlv2) fn battle_runes(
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
                for buff in buffs {
                    let blackboard: Vec<_> = buff.entries.into_iter()
                        .map(|(key, value, text)| json!({"key":key,"value":value.unwrap_or_default(),"valueStr":text}))
                        .collect();
                    out.push(json!({"key":buff.key,"blackboard":blackboard}));
                }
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

pub(in crate::rlv2) fn after_battle(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    player: &mut Value,
    stage: &str,
    island: bool,
    victory: bool,
    facts: &ExplorerBattleFacts,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    if (!island && stage != ASH_PIT)
        || (facts.first_death.is_none() && !facts.second_death && !facts.excavated)
    {
        return Ok(Vec::new());
    }
    let Some(constants) = explorer_constants(pkg) else {
        return Ok(Vec::new());
    };
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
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
        let id = constants.str("ShadvrFinalRelicId").unwrap_or(PACT);
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        pushes.extend(crate::rlv2::blackstream_relics::gain(state, pkg, &detail, &mut current, player, id, now)?);
        state.set_value(
            &["rlv2", "current", "inventory"],
            current["inventory"].take(),
        )?;
        pushes.extend(notify_ending(player, "ro6_ending_4"));
        pushes.push(push::random_relic(id));
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn extra_battle_reward(
    state: &mut PlayerState,
    detail: &Record<'_>,
    stage: &str,
    island: bool,
    now: i64,
    battle_id: &str,
    rewards: &mut Vec<Value>,
) {
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return;
    };
    let reward = if stage == AUTOPSY
        && has_relic(&current, BEACON)
        && !has_relic(&current, "rogue_6_relic_final_5")
    {
        Some(("rogue_6_relic_final_5".to_string(), false))
    } else if island
        && stage.starts_with("ro6_n_")
        && stage.ends_with("_dlc1")
        && explorer_available(state, &current)
    {
        let pool: Vec<_> = crate::rlv2::blackstream_relics::random_pool(state, detail, &current)
            .into_iter()
            .filter(|id| !has_relic(&current, id))
            .collect();
        pick_n(
            seed(now, THEME, &format!("excavated|{battle_id}")),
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
