mod act11d0;
mod act5d0;
mod default;
mod halfidle;

use dtnext_rules_core::some_or;
use dtnext_rules_core::activity::{is_boss_rush, main_entry_cleared};
use dtnext_rules_core::mission::{claim_status, ClaimGate, MissionStatus};
use super::*;
use crate::reward_claim::Selection;
use crate::activities::missions;
use crate::medal_progress::settle_claim_medals;

fn activity_rewards(
    state: &mut PlayerState,
    package: &Package,
    meta: &MissionDef,
) -> RuleResult<Vec<RewardBundle>> {
    RuleError::internal_if(meta.rewards.is_empty(), "活动任务缺少奖励定义")?;
    let mut rewards = meta.rewards.clone();
    // 早期活动用 NONE 表示未标注类型，数量为零的展示项已在读取任务时剔除。
    for reward in &mut rewards {
        if matches!(reward.item_type.as_str(), "NONE" | "DEFAULT") {
            reward.item_type = dtnext_rules_core::item::reward_type_name(package, &reward.id)
                .ok_or_else(|| RuleError::internal(format!("活动任务奖励缺少定义：{}", reward.id)))?;
        }
    }
    dtnext_rules_core::reward::replicate_rewards(state, package, &meta.mission_group, rewards)
}

pub fn confirm_activity_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    let outcome = claim_activity_missions(state, pkg, now, activity_id, claim)?;
    if outcome.changed {
        settle_claim_medals(state, pkg, now, activity_id)?;
    }
    Ok(outcome)
}

fn claim_activity_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    let open = if let Some(activity) = StageMissionActivity::for_edition(activity_id) {
        activity.open_edition(state, pkg, now, true) == Some(activity_id)
    } else {
        match activity_id {
            crate::default_activity::ID => return default::confirm(state, pkg, now, claim),
            mission_only::ID => match claim {
                ActivityClaim::Group(mission_only::ID) => return mission_only::confirm_group(state, pkg, now),
                ActivityClaim::Group(_) => return Ok(MissionOutcome::default()),
                _ => mission_only::reward_open(pkg, now),
            },
            main_buff::ID => !matches!(claim, ActivityClaim::Group(_)) && main_buff::claim_open(pkg, now),
            crate::act5d0::ORIGINAL | crate::act5d0::RERUN => true,
            crate::multiplayer::interlock::ID => return interlock::claim(state, pkg, now, claim),
            crate::multiplay::ID => crate::multiplay::mission_reward_activity(state, pkg, now).is_some(),
            crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
                crate::act11d0::edition_at(pkg, now, true) == Some(activity_id) && missions::act11d0::unlocked(state)
            }
            id if act19side::is_edition(id) => act19side::claim_open(state, pkg, now, id),
            id if act20side::is_edition(id) => main_entry_cleared(state),
            crate::act21side::ORIGINAL | crate::act21side::RERUN => {
                crate::act21side::edition_at(pkg, now, true) == Some(activity_id)
            }
            id if act25side::is_edition(id) => act25side::claim_open(state, pkg, now, id),
            id if act24side::is_edition(id) => true,
            crate::act27side::ORIGINAL | crate::act27side::RERUN => true,
            id if act29side::is_edition(id) => act29side::claim_open(state, pkg, now, id),
            crate::act32side::ID => crate::act32side::rewarding(pkg, now) && crate::act32side::unlocked(state),
            crate::act36side::ID => true,
            crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN => {
                act42side::claim_open(state, pkg, now, activity_id)
            }
            id if act44side::is_edition(id) => act44side::claim_open(state, pkg, now, id),
            crate::act45side::ID => act45side::claim_open(state, pkg, now),
            crate::autochess::data::ACTIVITY_ID => {
                return crate::autochess::regulation_missions::confirm(state, pkg, now, claim)
            }
            id if crate::autochess::data::is_legacy_activity(id) => {
                return crate::autochess::confirm_legacy_missions(state, pkg, id, now, claim)
            }
            crate::autochess_verify1::ID => {
                return crate::autochess_verify1::progression::confirm_missions(state, pkg, now, claim)
            }
            crate::halfidle::ID => crate::halfidle::missions::active(state, pkg, now),
            crate::arkodc::ACTIVITY_ID | crate::arkhub::ACTIVITY_ID | crate::act54side::ID => true,
            crate::act55side::ID => crate::act55side::rewarding(pkg, now) && crate::act55side::entered(state),
            crate::mainline_bp::ID => return crate::mainline_bp::claim_missions(state, pkg, now, claim),
            id if crate::mainss::is_activity(pkg, id) => mainss::claim_open(state, pkg, now, id),
            id if collection::is_activity(pkg, id) => return collection::confirm(state, pkg, now, id, claim),
            id if is_boss_rush(pkg, id) => true,
            id if crate::act9d0::is_activity(pkg, id) => act9d0::claim_open(state, pkg, now, id),
            id if crate::multiplay_v3::is_activity(pkg, id) => true,
            crate::multiplay_verify2::ID => crate::multiplay_verify2::missions::available(state, pkg, now),
            _ => return Ok(MissionOutcome::default()),
        }
    };
    let mut out = MissionOutcome::default();
    if !open {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return match activity_id {
            main_buff::ID => Err(RuleError::internal("第十二章战备支援缺少任务组")),
            crate::multiplay::ID => Err(RuleError::internal("罗德岛防御协议缺少活动任务配置")),
            _ => Ok(out),
        };
    };
    let mut requested = requested_missions(activity_id, claim, &group, &missions).peekable();
    match activity_id {
        crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
            if requested.peek().is_none() {
                return Ok(out);
            }
            refresh_wolumonde(state, pkg, now)?;
        }
        crate::halfidle::ID => missions::halfidle::refresh_group(state, pkg, &group, &missions)?,
        _ => {}
    }
    for meta in requested {
        match activity_id {
            crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
                act11d0::claim(state, pkg, now, meta, &group, &mut out)?;
            }
            crate::halfidle::ID => {
                halfidle::claim_refreshed(state, pkg, now, meta, &group, &mut out)?;
            }
            crate::multiplay::ID => multiplay::claim_one(state, pkg, now, meta, &group, &mut out)?,
            main_buff::ID => main_buff::claim_one(state, pkg, now, meta, &group, &mut out)?,
            _ => confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out)?,
        }
    }
    if activity_id == crate::halfidle::ID && out.changed {
        missions::halfidle::refresh_group(state, pkg, &group, &missions)?;
    }
    Ok(out)
}

pub(super) fn requested_missions<'a>(
    activity_id: &str,
    claim: ActivityClaim<'a>,
    group: &'a GroupDef,
    missions: &'a [MissionDef],
) -> impl Iterator<Item = &'a MissionDef> {
    let selection = match Selection::missions(activity_id, claim) {
        Selection::All => Selection::List(&group.mission_ids),
        selection => selection,
    };
    selection.in_request_order(missions.iter().map(|meta| (meta.id.as_str(), meta)))
        .map(|(_, meta)| meta)
}

// 开服、特勤节点和活动任务分别在独立的内容表中。
pub(super) fn confirm_data_only_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> RuleResult {
    if mission_id.starts_with("openserver_") {
        if let Some(rewards) = crate::open_server::missions::claim(state, pkg, now, mission_id)? {
            grant_mission_rewards(state, pkg, now, &rewards, out, crate::open_server::missions::BUCKET)?;
            out.changed = true;
        }
        return Ok(());
    }
    if let Some(meta) = special_operator_mission(pkg, mission_id) {
        if claim_status(
            state, pkg, &meta, |_| ClaimGate::Open,
            |state| {
                special_training_completed(state, pkg, &meta.mission_group, mission_id)
                    && owned_special_operators(state, pkg).contains(&meta.mission_group)
            },
        ) != MissionStatus::Claimable
        {
            return Ok(());
        }
        mark_claimed(state, SPECIAL_OPERATOR_MISSION_TYPE, mission_id)?;
        crate::special_operator::sync_mission_group(state, pkg, &meta.ty, &meta.mission_group)?;
        out.changed = true;
        return Ok(());
    }
    let meta = some_or!(activity_mission(pkg, mission_id), return Ok(()));
    if matches!(
        meta.mission_group.as_str(),
        "act13side" | "act13sre" | crate::mainline_bp::ID
    ) {
        return Ok(());
    }
    let result = confirm_activity_missions(
        state, pkg, now, &meta.mission_group, ActivityClaim::Single(mission_id),
    )?;
    append_granted(out, result.items, result.reward_items);
    out.group_rewards.extend(result.group_rewards);
    out.changed |= result.changed;
    Ok(())
}

fn confirm_loaded_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    let id = meta.mission_group.as_str();
    if matches!(id, crate::act5d0::ORIGINAL | crate::act5d0::RERUN) {
        return act5d0::claim(state, pkg, now, meta, group, out);
    }
    if is_boss_rush(pkg, id) {
        return boss_rush::confirm_mission(state, pkg, now, meta, group, out);
    }
    if crate::multiplay_v3::is_activity(pkg, id) {
        return multiplay_v3::confirm_mission(state, pkg, now, meta, group, out);
    }
    if !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(());
    }
    let generic_act9d0 = crate::act9d0::is_activity(pkg, id)
        && !crate::act9d0::custom_edition(id);
    if generic_act9d0 {
        let playing = crate::act9d0::playing(pkg, id, now);
        out.changed |= act9d0::update_mission(state, pkg, meta, playing, None)?;
    }
    let is_multiplay_verify2 = id == crate::multiplay_verify2::ID;
    if is_multiplay_verify2 {
        if !crate::multiplay_verify2::missions::available(state, pkg, now) {
            return Ok(());
        }
        let changed = some_or!(crate::multiplay_verify2::missions::update_mission(state, pkg, meta)?, return Ok(()));
        out.changed |= changed;
    }
    if crate::mainss::is_activity(pkg, id) {
        if !crate::mainss::entered(state)
            || state.get_i64(&["mission", "missionGroups", id]) == Some(1)
        {
            return Ok(());
        }
        // 关卡存档没有通关时间，兑换期只能领取活动期已经记录的进度。
        if crate::mainss::playing(pkg, id, now) {
            out.changed |= mainss::update_mission(state, pkg, meta, now)?;
        }
    }
    let siracusano = matches!(id, crate::act21side::ORIGINAL | crate::act21side::RERUN);
    let lone_trail = act25side::is_edition(id);
    let tuning = act29side::is_edition(id);
    let gunsmith = matches!(id, crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN);
    let informant = act44side::is_edition(id);
    let collab = act24side::is_edition(id);
    let volcano = crate::act27side::is_activity(id);
    let dorothy = act19side::is_edition(id);
    let available = match id {
        mission_only::ID => mission_only::reward_open(pkg, now) && mission_only::objective_complete(state, meta),
        crate::arkhub::ACTIVITY_ID | crate::act54side::ID | crate::act32side::ID
        | crate::act36side::ID | crate::act45side::ID => {
            main_entry_cleared(state)
        }
        crate::arkodc::ACTIVITY_ID => act53side::claim_open(state, pkg, now),
        _ if collab || volcano || informant => main_entry_cleared(state),
        _ if gunsmith => act42side::claim_open(state, pkg, now, id),
        _ => true,
    };
    if !available {
        return Ok(());
    }
    out.changed |= match id {
        crate::act54side::ID | crate::act55side::ID => stage::records::refresh_capped(state, pkg, meta)?,
        crate::act32side::ID | crate::act36side::ID => stage::records::update_cumulative(state, pkg, meta, None)?,
        crate::act45side::ID => act45side::update(state, pkg, meta)?,
        crate::arkodc::ACTIVITY_ID => match act53side::refresh_mission(state, pkg, meta)? {
            Some(changed) => changed,
            None => return Ok(()),
        },
        _ if collab => act24side::update_mission(state, pkg, meta, None)?,
        _ if volcano => act27side::update(state, pkg, meta, None)?,
        _ if crate::act13d5::is_edition(id) => update_act13d5_mission(state, pkg, meta, None)?,
        _ if dorothy => act19side::update_mission(state, pkg, meta, None)?,
        _ if tuning => act29side::refresh_claim(state, pkg, now, meta, group)?,
        _ if act20side::is_edition(id) => act20side::refresh_claim(state, pkg, now, meta, group)?,
        _ if gunsmith || informant || StageMissionActivity::for_edition(id).is_some() => {
            stage::clear::refresh_mission(state, pkg, meta)?
        }
        _ => false,
    };
    if !claimable_progress(state, pkg, meta)
        || ((siracusano || tuning || lone_trail) && !main_entry_cleared(state))
    {
        return Ok(());
    }
    let rewards = activity_rewards(state, pkg, meta)?;
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    out.changed = true;
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty)?;
    if collab {
        refresh_act24side_missions(state, pkg, id, now)?;
    }
    complete_rewardless_activity_group(state, id, group)
}
