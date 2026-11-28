use super::*;
use crate::act5d0::{accessible, edition_at, token_id};

pub fn refresh_act5d0(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let Some(id) = edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !accessible(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in &missions {
        if state_of(state, &meta.ty, &meta.id) < MISSION_STATE_ACTIVE
            && conditions_met(state, pkg, meta)
        {
            write_node(state, meta, MISSION_STATE_ACTIVE, 1, 0)?;
        }
    }
    Ok(())
}

pub(crate) fn record_act5d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
    stats: &Value,
) -> Result<(), RuleError> {
    if !matches!(rank, 2 | 3) || !crate::act5d0::stage_belongs(stage_id) {
        return Ok(());
    }
    let Some(id) = edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    if !accessible(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    // 两期关卡存档共用，评定只根据本期实际发生的战斗推进。
    for meta in &missions {
        if achieved(meta, stage_id, rank, stats)
            && state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED
            && !progress_full(state, meta)
            && conditions_met(state, pkg, meta)
        {
            write_node(state, meta, MISSION_STATE_ACTIVE, 1, 1)?;
        }
    }
    Ok(())
}

fn achieved(meta: &MissionDef, stage_id: &str, rank: i64, stats: &Value) -> bool {
    let param = |i| param_at(meta, i);
    let rank_at_least = |i| {
        param(i)
            .parse::<i64>()
            .is_ok_and(|required| rank >= required)
    };
    match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0") => param(1) == stage_id && rank_at_least(2),
        ("CompleteStageAct", "1") => param(1) == stage_id && rank_at_least(3),
        ("CompleteStageCondition", condition) if param(2) == stage_id && rank_at_least(1) => {
            let Ok(required) = param(4).parse::<i64>() else {
                return false;
            };
            let key = param(3);
            let count = match condition {
                "0" | "4" => stat_count(&stats["skillTrigStats"], |row| row["skillId"] == key),
                "2" | "3" => deployments(stats, key),
                _ => None,
            };
            count.is_some_and(|count| match condition {
                "0" | "2" => count >= required,
                _ => count <= required,
            })
        }
        _ => false,
    }
}

fn stat_count(rows: &Value, matches: impl Fn(&Value) -> bool) -> Option<i64> {
    rows.as_array()?
        .iter()
        .filter(|row| matches(&row["Key"]))
        .try_fold(0i64, |sum, row| {
            Some(sum.saturating_add(nonnegative(&row["Value"])?))
        })
}

fn nonnegative(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|&count| count >= 0)
}

fn deployments(stats: &Value, id: &str) -> Option<i64> {
    let deployed = stat_count(&stats["charStats"], |key| {
        key["counterType"] == "SPAWN" && key["charId"] == id
    });
    // 手动部署与装置卡生成的统计可能同时出现，取较大值避免重复计数。
    let spawned = nonnegative(&stats["extraBattleInfo"][format!("SPAWN,{id}")]);
    deployed.into_iter().chain(spawned).max()
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if edition_at(pkg, now, true) != Some(id) || !accessible(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(id, request, &group, &mut one);
    for id in ids {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            claim(state, pkg, now, meta, &group, &mut out)?;
        }
    }
    Ok(out)
}

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let id = &meta.mission_group;
    if edition_at(pkg, now, true) != Some(id.as_str())
        || !accessible(state)
        || !group.mission_ids.contains(&meta.id)
        || !group_unlocked(state, group)
        || state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    let [reward] = meta.rewards.as_slice() else {
        return Err(RuleError::internal("喧闹法则评定奖励配置无效"));
    };
    if token_id(id) != Some(reward.id.as_str()) || reward.item_type != "ACTIVITY_ITEM" {
        return Err(RuleError::internal("喧闹法则评定奖励不是当期终极企鹅勋章"));
    }
    crate::act5d0::add_points(state, id, reward.count)?;
    state.set_i64(
        &[
            "mission",
            "missions",
            ACTIVITY_MISSION_TYPE,
            &meta.id,
            "state",
        ],
        MISSION_STATE_CLAIMED,
    )?;
    complete_rewardless_activity_group(state, id, group)?;

    let item = GrantedItem {
        id: reward.id.clone(),
        count: reward.count,
        ty: reward.item_type.clone(),
    };
    out.reward_items.push(json!({
        "id": item.id, "count": item.count, "type": item.ty, "charGet": null,
    }));
    merge_items(&mut out.items, vec![item]);
    out.changed = true;
    Ok(())
}
