//! 结局战斗只消费实际关卡和战报中的单位事件。
use super::*;

const EXCAVATED: i64 = 4;
const SECOND_DEATH: i64 = 2;
const FIRST_DEATH: i64 = 1;
fn explorer_constants(pkg: &Package) -> Option<Record<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?
        .table("GridZone")?
        .table("ModuleConsts")
}

fn event_units<'a>(constants: &Record<'a>, key: &str) -> Vec<&'a str> {
    constants
        .list(key)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.str(index)))
        .collect()
}

pub(in crate::rlv2) fn battle_facts(pkg: &Package, report: &Value) -> i64 {
    let Some(constants) = explorer_constants(pkg) else {
        return 0;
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
    keyed.chain(pairs).fold(0, |facts, (key, value)| {
        if !value.as_i64().is_some_and(|count| count > 0) {
            return facts;
        }
        let Some((unit, event)) = key.strip_prefix("SIMPLE,").and_then(|s| s.split_once(','))
        else {
            return facts;
        };
        facts
            | if event == exited && excavation.contains(&unit) {
                EXCAVATED
            } else if event == died && first.contains(&unit) {
                FIRST_DEATH
            } else if event == died && (excavation.contains(&unit) || unit == "trap_348_shadvr2") {
                SECOND_DEATH
            } else {
                0
            }
    })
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
    pkg: &Package,
    player: &mut Value,
    stage: &str,
    island: bool,
    victory: bool,
    facts: i64,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    if (!island && stage != ASH_PIT) || facts == 0 {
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
    if deaths == 0 && facts & FIRST_DEATH != 0 {
        crate::ext::ext_set_i64(state, EXPLORER, 1)?;
        if let Some(event) = constants.str("ShadvrDieEventId") {
            pushes.extend(event_units(&constants, "ShadvrFirstDieTrapIds").into_iter().map(|unit| {
                json!({"path":"rlv2BattleEventSimple","payload":{"eventId":event,"unitId":unit}})
            }));
        }
    } else if deaths == 1 && has_relic(&current, OMEN) && facts & (FIRST_DEATH | SECOND_DEATH) != 0
    {
        crate::ext::ext_set_i64(state, EXPLORER, 2)?;
    } else if stage == ASH_PIT
        && victory
        && facts & EXCAVATED != 0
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
        pushes.push(json!({"path":"rlv2GotRandRelic","payload":{"idList":[id]}}));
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
