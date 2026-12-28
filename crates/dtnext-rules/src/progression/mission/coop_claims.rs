//! Co-op claims share a boundary, not eligibility, event currency or medals.

pub(super) mod interlock {
    use super::super::*;
    use crate::multiplayer::interlock::{missions_open, refresh_mission_nodes, ID};

    pub(in super::super) fn claim(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        request: ActivityClaim<'_>,
    ) -> RuleResult<MissionOutcome> {
        let mut out = MissionOutcome::default();
        if !missions_open(state, package, now) || matches!(request, ActivityClaim::Group(_)) {
            return Ok(out);
        }
        let (group, missions) = activity_missions(package, ID).or_internal("联锁竞赛缺少任务配置")?;
        refresh_mission_nodes(state, &missions)?;
        for meta in requested_missions(ID, request, &group, &missions) {
            if !claimable_progress(state, package, meta) {
                continue;
            }
            grant_mission_rewards(state, package, now, &meta.rewards, &mut out, ACTIVITY_MISSION_TYPE)?;
            common::mark_progress_claimed(state, meta, MissionProgress { target: 1, value: 1 })?;
            out.changed = true;
        }
        complete_rewardless_activity_group(state, ID, &group)?;
        Ok(out)
    }
}

pub(super) mod multiplay {
    use dtnext_rules_core::some_or;
    use super::super::*;
    use crate::multiplay::{claim_progress, mission_reward_activity, ID};

    pub(in super::super) fn claim_one(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult {
        if meta.mission_group != ID {
            return Ok(());
        }
        let linked = some_or!(mission_reward_activity(state, pkg, now), return Ok(()));
        if !group.mission_ids.iter().any(|id| id == &meta.id)
            || !group_unlocked(state, group)
            || !conditions_met(state, pkg, meta)
        {
            return Ok(());
        }
        let progress = some_or!(claim_progress(state, pkg, meta), return Ok(()));
        if progress.value < progress.target {
            return Ok(());
        }

        let wallet_token = crate::act9d0::token(pkg, &linked);
        let wallet_shop = pkg
            .record(ACTIVITY_TABLE, "BasicInfo", &linked)
            .and_then(|row| row.str("TemplateShopId"));
        if meta.rewards.iter().any(|reward| {
            reward.item_type == "ACTIVITY_ITEM"
                && (wallet_token != Some(reward.id.as_str())
                    || wallet_shop.is_none_or(str::is_empty)
                    || !crate::act9d0::rewarding(pkg, &linked, now))
        }) {
            return Err(RuleError::internal(
                "罗德岛防御协议缺少关联活动商店代币配置",
            ));
        }
        grant_mission_rewards(state, pkg, now, &meta.rewards, out, &meta.ty)?;
        common::mark_progress_claimed(state, meta, progress)?;
        out.changed = true;
        complete_rewardless_activity_group(state, ID, group)
    }
}

pub(super) mod multiplay_v3 {
    use super::super::*;
    use crate::multiplay_v3::missions;

    pub(in super::super) fn confirm_mission(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult {
        let id = meta.mission_group.as_str();
        let Some(changed) = missions::prepare_claim(state, pkg, now, meta, group)? else {
            return Ok(());
        };
        out.changed |= changed;
        if !claimable_progress(state, pkg, meta) {
            return Ok(());
        }
        grant_mission_rewards(state, pkg, now, &meta.rewards, out, ACTIVITY_MISSION_TYPE)?;
        missions::unlock_title(state, pkg, id, &meta.id)?;
        mark_claimed(state, &meta.ty, &meta.id)?;
        complete_rewardless_activity_group(state, id, group)?;
        let medals = crate::multiplay_v3::settle_medals(state, pkg, now, id, None)?;
        crate::system_push::enqueue_medals(state, medals)?;
        out.changed = true;
        Ok(())
    }
}
