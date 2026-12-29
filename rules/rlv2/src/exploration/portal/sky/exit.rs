use super::layout::{INCIDENT, NodeKind};
use super::*;

pub(crate) fn leave_trial(state: &mut PlayerState, player: &mut Value) -> RuleResult<bool> {
    let path = ["rlv2", "run", "sky", "trialFrom"];
    let position = some_or!(crate::ext::ext_get(state, &path), return Ok(false));
    player["cursor"]["position"] = position;
    if let Some(trace) = player["trace"].as_array_mut() {
        trace.pop();
    }
    crate::ext::ext_remove(state, &path)?;
    Ok(true)
}

// Mark the node complete before looking at the mission: the final candle can
// be restored here, before the exhaustion check sends the player back.
pub(crate) fn finish(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    index: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let path = zone_path(zone);
    let Some(node) = current.pointer_mut(&format!("{path}/nodes/{index}")) else {
        return Ok(Vec::new());
    };
    let kind = node["type"].i64_or_zero();
    let newly_completed = node["state"].as_i64() == Some(SKY_UNLOCK) && !is_repeatable(pkg, kind);
    if newly_completed {
        node["state"] = json!(SKY_CLOSE);
    }
    if kind == TRIAL_GATE.value
        && crate::ext::ext_remove(state, &["rlv2", "run", "sky", "trialFrom"])?
    {
        change_ap(current, player, -1)?;
        crate::training::spent(state, current, "spZoneSteps", 1)?;
    }
    let index = index.parse::<i64>().map_err(|_| RuleError::internal("岁兽残识节点索引无效"))?;
    let (x, y) = (index / 100, index % 100);
    let mut unlocked = 0;
    for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
        if let Some(node) = current.pointer_mut(&format!("{path}/nodes/{}", node_key(x, y))) {
            if node["state"].as_i64() == Some(0) {
                node["state"] = json!(SKY_UNLOCK);
                unlocked += 1;
            }
        }
    }
    run_counter_add(state, &["skyUnlockedNodes"], unlocked);
    if !newly_completed {
        return Ok(Vec::new());
    }
    let kind = some_or!(KINDS.into_iter().find(|entry| entry.value == kind), return Ok(Vec::new()));
    node_completion_rewards(state, pkg, detail, current, player, &path, kind, now)
}

#[allow(clippy::too_many_arguments)]
fn node_completion_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    zone_path: &str,
    completed: NodeKind,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let held: BTreeSet<_> = current["inventory"]["relic"].as_object()
        .into_iter().flat_map(|slots| slots.values())
        .filter_map(|item| item["id"].as_str().map(str::to_owned)).collect();
    let mut pushes = Vec::new();
    for id in held {
        let used = ["rlv2", "run", "sky", "nodeFinishRewards", &id];
        if crate::ext::ext_get(state, &used).is_some() {
            continue;
        }
        for buff in relic_buffs(pkg, "rogue_5", &id).into_iter().flatten() {
            if buff.key != "node_finish_all_reward" {
                continue;
            }
            let (Some(resource), Some(types), Some(count)) =
                (buff.text("id"), buff.text("node_sky"), buff.num("count")) else { continue };
            if !count.is_finite() || count.fract() != 0.0 || !(1.0..=f64::from(i32::MAX)).contains(&count) {
                continue;
            }
            // Named relic pools do not identify concrete items in this package.
            if !matches!(roguelike_item_type(detail, &resource),
                Some("SPECIAL_ZONE_AP" | "DIVINATION_KIT"))
            {
                continue;
            }
            let names = types.split(',').map(str::trim).collect::<BTreeSet<_>>();
            let all_complete = names.contains(completed.name)
                && current.pointer(&format!("{zone_path}/nodes")).and_then(Value::as_object)
                    .is_some_and(|nodes| {
                        // 普通与首领变体属于同一可见类别「传说」；不把完全没有
                        // 拾遗或传说节点的特殊布局当作完成了那个类别。
                        let family = |name: &str| match name {
                            "INCIDENT" | "INCIDENT_BOSS" => INCIDENT.value,
                            name => KINDS.iter().find(|entry| entry.name == name)
                                .map_or(0, |entry| entry.value),
                        };
                        let mut remaining: BTreeSet<_> = names.iter().map(|name| family(name)).collect();
                        for node in nodes.values() {
                            let Some(kind) = KINDS.iter().find(|entry|
                                node["type"].as_i64() == Some(entry.value) && names.contains(entry.name)
                            ) else { continue };
                            if node["state"].as_i64() != Some(SKY_CLOSE) {
                                return false;
                            }
                            remaining.remove(&family(kind.name));
                        }
                        remaining.is_empty()
                    });
            if !all_complete {
                continue;
            }
            pushes.extend(RunRewards::new(pkg, "rogue_5", detail, now)
                .give(state, player, current, &resource, count as i64)?);
            crate::ext::ext_set_i64(state, &used, 1)?;
            pushes.push(crate::push::message("rlv2FinishRelicMission", json!({"relicId":id})));
            break;
        }
    }
    Ok(pushes)
}

pub(crate) fn leave_if_exhausted(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    if ap(current, zone) > 0 {
        return Ok(false);
    }
    leave(state, pkg, current, player, zone)
}

pub(crate) fn leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    let Some(sky) = current.pointer_mut(&zone_path(zone)) else { return Ok(false) };
    let cursor = crate::ext::ext_get(state, ENTRY).or_internal("岁兽残识返回位置缺失")?;
    if matches!(sky["id"].as_str(), Some("zone_sky_1" | "zone_sky_3")) {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "leftFeishi"], 1)?;
    }
    let remaining = sky["ap"].i64_or_zero();
    sky["ap"] = json!(0);
    if remaining > 0 && keeps_candle(pkg, &current["game"]) {
        let item = sky_module(pkg).and_then(|module| sky_ap_item(&module))
            .or_bad_request("原包缺少岁兽残识行动点物品")?;
        consumable_add(current, item, remaining);
    }
    player["cursor"] = cursor;
    crate::ext::ext_remove(state, ENTRY)?;
    Ok(true)
}

fn keeps_candle(pkg: &Package, game: &Value) -> bool {
    if game["theme"] != "rogue_5" || game["mode"] != "CHALLENGE" { return false; }
    game["predefined"].as_str().and_then(|id| {
        pkg.rogue_detail("rogue_5")?.dict_record("Challenges", id)
    }).is_some_and(|challenge| {
        dtnext_data::record::strings(challenge.list("ChallengeConditionDes"))
            .any(|clause| clause == "离开岁兽残识时不再清空烛火")
    })
}

pub(crate) fn battle_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    battle_id: &str,
) -> RuleResult<Vec<Value>> {
    let random = random::keyed(state, current, "battle", &format!("sky-battle|{battle_id}"));
    let reward = |index: usize, id: &str, amount: i64| {
        json!({"index":index,"done":0,"items":[{"id":id,"count":amount,"sub":0}]})
    };
    let mut rewards = vec![reward(0, "rogue_5_divinationkit", 2)];
    if let Some(relic) = rogue_5_mechanics::pick_relics(state, detail, current, false, random, 1)?.first() {
        rewards.push(reward(1, relic, 1));
    }
    Ok(rewards)
}
