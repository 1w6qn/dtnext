use dtnext_rules_core::some_or;
use dtnext_rules_core::activity::is_boss_rush;
use dtnext_rules_core::mission::{claim_status, ClaimGate, MissionStatus};
use super::*;
use std::collections::HashMap;
use crate::activities::missions::{act11d0, halfidle, stage_records};
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;

mod act11d0_claims {
    use super::*;
    use crate::act11d0::RERUN;
    use crate::activities::missions::act11d0::{inherited_diary, unlocked};

    pub(super) fn claim(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult {
        if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        if inherited_diary(meta)
            .is_some_and(|original| state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED)
        {
            return Ok(());
        }
        if !claimable_progress(state, pkg, meta) {
            return Ok(());
        }
        let mut rewards = Vec::new();
        for reward in &meta.rewards {
            if meta.mission_group == RERUN && reward.item_type == "FURN" {
                rewards.extend(crate::act11d0::replicate_furniture(state, pkg, reward)?);
            } else {
                rewards.push(reward.clone());
            }
        }
        grant_mission_rewards(state, pkg, now, &rewards, out, ACTIVITY_MISSION_TYPE)?;
        mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
        complete_rewardless_activity_group(state, &meta.mission_group, group)?;
        settle_activity_medals(state, pkg, now, ActivityScope::Wolumonde)?;
        out.changed = true;
        Ok(())
    }
}

mod act55side_claims {
    use super::*;
    use crate::act55side::{entered, rewarding, ID};

    pub(super) fn confirm(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        claim: ActivityClaim<'_>,
    ) -> RuleResult<MissionOutcome> {
        let mut out = MissionOutcome::default();
        if !rewarding(pkg, now) || !entered(state) {
            return Ok(out);
        }
        let Some((group, missions)) = activity_missions(pkg, ID) else {
            return Ok(out);
        };
        if !group_unlocked(state, &group) {
            return Ok(out);
        }
        for meta in requested_missions(ID, claim, &group, &missions, DuplicateIds::Skip) {
            out.changed |= stage_records::refresh_capped(state, pkg, meta)?;
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out)?;
        }
        if !out.reward_items.is_empty() {
            settle_activity_medals(state, pkg, now, ActivityScope::Act55SideMissions)?;
        }
        Ok(out)
    }
}

mod act5d0_claims {
    use super::*;
    use crate::act5d0::{accessible, edition_at, token_id};

    pub(super) fn claim(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult {
        let id = &meta.mission_group;
        if edition_at(pkg, now, true) != Some(id.as_str())
            || !accessible(state)
            || !group.mission_ids.contains(&meta.id)
            || !group_unlocked(state, group)
            || !claimable_progress(state, pkg, meta)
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
        mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
        complete_rewardless_activity_group(state, id, group)?;

        rewards::record_item(&mut out.items, &mut out.reward_items, reward);
        out.changed = true;
        Ok(())
    }
}

mod default_activity_claims {
    use super::*;
    use crate::default_activity as event;

    pub(super) fn confirm(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        claim: ActivityClaim<'_>,
    ) -> RuleResult<MissionOutcome> {
        let mut out = MissionOutcome::default();
        if !event::rewarding(package, now) || !event::entered(state) {
            return Ok(out);
        }
        let Some((group, missions)) = activity_missions(package, event::ID) else {
            return Ok(out);
        };
        let mut next = state.fork();
        event::refresh(&mut next, package, now)?;
        let playing = event::playing(package, now);
        for meta in requested_missions(event::ID, claim, &group, &missions, DuplicateIds::Skip) {
            out.changed |= act9d0::update_mission(&mut next, package, meta, playing, None)?;
            confirm_loaded_activity_mission(&mut next, package, now, meta, &group, &mut out)?;
        }
        *state = next;
        Ok(out)
    }
}

mod halfidle_claims {
    use super::*;
    use crate::activities::missions::halfidle::refresh;
    use crate::halfidle::missions::active;

    pub(super) fn claim_one(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult {
        if !active(state, pkg, now) {
            return Ok(());
        }
        refresh(state, pkg, now)?;
        if claim_refreshed(state, pkg, now, meta, group, out)? {
            refresh(state, pkg, now)?;
        }
        Ok(())
    }

    pub(super) fn claim_refreshed(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
        out: &mut MissionOutcome,
    ) -> RuleResult<bool> {
        if !claimable_progress(state, pkg, meta)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(false);
        }

        let mut rewards = Vec::new();
        for reward in &meta.rewards {
            if reward.id == crate::halfidle::ELITE_PACK {
                rewards.extend(crate::halfidle::elite_pack_contents(pkg, reward)?);
            } else {
                rewards.push(reward.clone());
            }
        }
        let granted = crate::grant::grant_rewards_with_chars(state, pkg, now, &rewards)?;
        if rewards.iter().any(|reward| {
            !granted
                .items
                .iter()
                .any(|item| item.id == reward.id && item.ty == reward.item_type && item.count >= reward.count)
        }) {
            return Err(RuleError::internal("次生预案任务奖励未完整发放"));
        }
        mark_claimed(state, &meta.ty, &meta.id)?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed = true;
        Ok(true)
    }
}

mod payout {
    use super::{act9d0, default_activity, mission_only};
    use crate::{act19side, act20side, act21side, act27side, act29side, act38side, act44side, act46side};
    use crate::act42side::{content as gunsmith, economy as pacifier};
    use dtnext_rules_core::activity::act25side as lone_trail;
    use dtnext_rules_core::mission::MissionDef;
    use dtnext_rules_core::prelude::*;
    use std::borrow::Cow;

    pub(super) fn rewards<'a>(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &'a MissionDef,
        generic_act9d0: bool,
    ) -> RuleResult<Cow<'a, [RewardBundle]>> {
        if generic_act9d0 {
            return act9d0::claim_rewards(state, pkg, meta).map(Cow::Owned);
        }
        let edition = meta.mission_group.as_str();
        let rerun = match edition {
            crate::default_activity::ID => return Ok(Cow::Owned(default_activity::rewards(meta))),
            mission_only::ID => return mission_only::task_rewards(pkg, meta).map(Cow::Owned),
            crate::act13d5::RERUN => {
                return Ok(Cow::Owned(meta.rewards.iter().cloned()
                    .flat_map(|reward| crate::act13d5::rerun_rewards(pkg, state, reward))
                    .collect()));
            }
            act19side::ORIGINAL | act19side::RERUN => edition == act19side::RERUN,
            act21side::ORIGINAL | act21side::RERUN => {
                RuleError::internal_if(meta.rewards.is_empty(), "宴会菜单缺少奖励定义")?;
                edition == act21side::RERUN
            }
            lone_trail::ORIGINAL | lone_trail::RERUN => {
                RuleError::internal_if(meta.rewards.is_empty(), "孤星指令目录缺少奖励定义")?;
                edition == lone_trail::RERUN
            }
            act29side::ORIGINAL | act29side::RERUN => edition == act29side::RERUN,
            gunsmith::ORIGINAL | gunsmith::RERUN => {
                RuleError::internal_if(meta.rewards.is_empty(), "哄睡指标缺少奖励定义")?;
                edition == gunsmith::RERUN
            }
            act20side::RERUN | act27side::RERUN | act38side::RERUN | act44side::RERUN | act46side::RERUN => true,
            _ => return Ok(Cow::Borrowed(&meta.rewards)),
        };
        let mut grants = Vec::with_capacity(meta.rewards.len());
        for mut reward in meta.rewards.iter().cloned() {
            resolve_type(pkg, edition, &mut reward)?;
            if rerun && reward.item_type == "FURN" {
                grants.extend(match edition {
                    act21side::RERUN => act21side::economy::replicate_furniture(state, pkg, &reward)?,
                    lone_trail::RERUN => crate::act25side::replicate_furniture(state, pkg, &reward)?,
                    _ => dtnext_rules_core::reward::replicate_furniture(state, pkg, edition, &reward)?,
                });
            } else {
                grants.push(reward);
            }
        }
        Ok(Cow::Owned(grants))
    }

    // 历史任务表沿用旧物品类型编号，按各期奖励目录还原。
    fn resolve_type(pkg: &Package, edition: &str, reward: &mut RewardBundle) -> RuleResult {
        use act21side::economy::{ORIGINAL_COIN, RERUN_COIN};
        let id = reward.id.as_str();
        reward.item_type = match (edition, id) {
            (act19side::ORIGINAL | act19side::RERUN, _) => match id {
                "char_135_halo" => "CHAR".into(),
                _ if id.starts_with("furni_") => "FURN".into(),
                _ => dtnext_rules_core::item::item_type_name(pkg, id)
                    .ok_or_else(|| RuleError::internal(format!("绿野幻梦任务奖励定义缺失：{id}")))?,
            },
            (act21side::ORIGINAL | act21side::RERUN, ORIGINAL_COIN | RERUN_COIN)
            | (act29side::ORIGINAL | act29side::RERUN, "act29side_token_erin" | "act29side_token_erin_rep_1")
            | (lone_trail::ORIGINAL | lone_trail::RERUN, lone_trail::ORIGINAL_COIN | lone_trail::RERUN_COIN)
            | (gunsmith::ORIGINAL | gunsmith::RERUN, pacifier::ORIGINAL_COIN | pacifier::RERUN_COIN) => {
                "ACTIVITY_ITEM".into()
            }
            (lone_trail::ORIGINAL | lone_trail::RERUN, "char_1031_slent2")
            | (gunsmith::ORIGINAL | gunsmith::RERUN, "char_4194_rmixer") => "CHAR".into(),
            (lone_trail::ORIGINAL | lone_trail::RERUN | gunsmith::ORIGINAL | gunsmith::RERUN, _) => match id {
                "mod_unlock_token" => "MATERIAL".into(),
                _ if id.starts_with("furni_") => "FURN".into(),
                _ if matches!(edition, lone_trail::ORIGINAL | lone_trail::RERUN) => {
                    return Err(RuleError::internal("孤星指令目录奖励类型无效"));
                }
                _ => return Err(RuleError::internal("哄睡指标奖励类型无效")),
            },
            _ => return Ok(()),
        };
        Ok(())
    }
}


fn uses_racing_activity_group(pkg: &Package, activity_id: &str) -> bool {
    pkg.record(ACTIVITY_TABLE, "BasicInfo", activity_id)
        .and_then(|activity| pkg.enum_name(dtnext_data::enums::ACTIVITY_TYPE, activity.i64("Type")?))
        == Some("TYPE_ACT20SIDE")
}

pub fn confirm_activity_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    if let Some(activity) = StageMissionActivity::for_edition(activity_id) {
        if activity.open_edition(state, pkg, now, true) != Some(activity_id) {
            return Ok(MissionOutcome::default());
        }
        return confirm_activity_ids(state, pkg, now, activity_id, claim, DuplicateIds::Skip);
    }
    let (open, duplicates) = match activity_id {
        crate::default_activity::ID => return default_activity_claims::confirm(state, pkg, now, claim),
        mission_only::ID => match claim {
            ActivityClaim::Group(mission_only::ID) => return mission_only::confirm_group(state, pkg, now),
            ActivityClaim::Group(_) => return Ok(MissionOutcome::default()),
            _ => (mission_only::reward_open(pkg, now), DuplicateIds::Keep),
        },
        main_buff::ID => (
            !matches!(claim, ActivityClaim::Group(_)) && main_buff::claim_open(pkg, now),
            DuplicateIds::Keep,
        ),
        crate::act5d0::ORIGINAL | crate::act5d0::RERUN => (true, DuplicateIds::Keep),
        crate::multiplayer::interlock::ID => return interlock::claim(state, pkg, now, claim),
        crate::multiplay::ID => (crate::multiplay::mission_reward_activity(state, pkg, now).is_some(), DuplicateIds::Keep),
        crate::act11d0::ORIGINAL | crate::act11d0::RERUN => (
            crate::act11d0::edition_at(pkg, now, true) == Some(activity_id) && act11d0::unlocked(state),
            DuplicateIds::Skip,
        ),
        id if act19side::is_edition(id) => (act19side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        id if uses_racing_activity_group(pkg, id) => (true, DuplicateIds::Skip),
        crate::act21side::ORIGINAL | crate::act21side::RERUN => (
            crate::act21side::edition_at(pkg, now, true) == Some(activity_id),
            DuplicateIds::Skip,
        ),
        id if act25side::is_edition(id) => (act25side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        id if act24side::is_edition(id) => (true, DuplicateIds::Skip),
        crate::act27side::ORIGINAL | crate::act27side::RERUN => (true, DuplicateIds::Keep),
        id if act29side::is_edition(id) => (act29side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        crate::act32side::ID => (
            crate::act32side::rewarding(pkg, now) && crate::act32side::unlocked(state),
            DuplicateIds::Skip,
        ),
        crate::act36side::ID => (true, DuplicateIds::Keep),
        crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN => (
            act42side::claim_open(state, pkg, now, activity_id),
            DuplicateIds::Skip,
        ),
        id if act44side::is_edition(id) => (act44side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        crate::act45side::ID => (act45side::claim_open(state, pkg, now), DuplicateIds::Keep),
        crate::autochess::data::ACTIVITY_ID => {
            return crate::autochess::regulation_missions::confirm(state, pkg, now, claim)
        }
        id if crate::autochess::data::is_legacy_activity(id) => {
            return crate::autochess::confirm_legacy_missions(state, pkg, id, now, claim)
        }
        crate::autochess_verify1::ID => {
            return crate::autochess_verify1::progression::confirm_missions(state, pkg, now, claim)
        }
        crate::halfidle::ID => (crate::halfidle::missions::active(state, pkg, now), DuplicateIds::Skip),
        crate::arkodc::ACTIVITY_ID | crate::act54side::ID => (true, DuplicateIds::Skip),
        crate::act55side::ID => return act55side_claims::confirm(state, pkg, now, claim),
        crate::mainline_bp::ID => return crate::mainline_bp::claim_missions(state, pkg, now, claim),
        id if crate::mainss::is_activity(pkg, id) => {
            (mainss::claim_open(state, pkg, now, id), DuplicateIds::Keep)
        }
        id if collection::is_activity(pkg, id) => return collection::confirm(state, pkg, now, id, claim),
        id if is_boss_rush(pkg, id) => (true, DuplicateIds::Skip),
        id if crate::act9d0::is_activity(pkg, id) => {
            (act9d0::claim_open(state, pkg, now, id), DuplicateIds::Skip)
        }
        id if crate::multiplay_v3::is_activity(pkg, id) => (true, DuplicateIds::Skip),
        crate::multiplay_verify2::ID => (
            crate::multiplay_verify2::missions::available(state, pkg, now),
            DuplicateIds::Skip,
        ),
        _ => return Ok(MissionOutcome::default()),
    };
    if !open {
        return Ok(MissionOutcome::default());
    }
    confirm_activity_ids(state, pkg, now, activity_id, claim, duplicates)
}

pub(super) enum DuplicateIds {
    Keep,
    Skip,
}

fn confirm_activity_ids(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
    duplicates: DuplicateIds,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return match activity_id {
            main_buff::ID => Err(RuleError::internal("第十二章战备支援缺少任务组")),
            crate::multiplay::ID => Err(RuleError::internal("罗德岛防御协议缺少活动任务配置")),
            _ => Ok(out),
        };
    };
    let mut requested = requested_missions(activity_id, claim, &group, &missions, duplicates).peekable();
    match activity_id {
        crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
            if requested.peek().is_none() {
                return Ok(out);
            }
            refresh_wolumonde(state, pkg, now)?;
        }
        crate::halfidle::ID => halfidle::refresh_group(state, pkg, &group, &missions)?,
        _ => {}
    }
    for meta in requested {
        match activity_id {
            crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
                act11d0_claims::claim(state, pkg, now, meta, &group, &mut out)?;
            }
            crate::halfidle::ID => {
                halfidle_claims::claim_refreshed(state, pkg, now, meta, &group, &mut out)?;
            }
            crate::multiplay::ID => multiplay::claim_one(state, pkg, now, meta, &group, &mut out)?,
            main_buff::ID => main_buff::claim_one(state, pkg, now, meta, &group, &mut out)?,
            _ => confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out)?,
        }
    }
    if activity_id == crate::halfidle::ID && out.changed {
        halfidle::refresh_group(state, pkg, &group, &missions)?;
    }
    Ok(out)
}

pub(super) fn requested_missions<'a>(
    activity_id: &str,
    claim: ActivityClaim<'a>,
    group: &'a GroupDef,
    missions: &'a [MissionDef],
    duplicates: DuplicateIds,
) -> impl Iterator<Item = &'a MissionDef> {
    let (single, ids): (_, &[String]) = match claim {
        ActivityClaim::Single(id) => (missions.iter().find(|meta| meta.id == id), &[]),
        ActivityClaim::List(ids) => (None, ids),
        ActivityClaim::Group(id) if id == activity_id => (None, &group.mission_ids),
        ActivityClaim::Group(_) => (None, &[]),
    };
    let mut by_id = HashMap::new();
    if !ids.is_empty() {
        for meta in missions {
            by_id.entry(meta.id.as_str()).or_insert(meta);
        }
    }
    single.into_iter().chain(ids.iter().filter_map(move |id| match duplicates {
        DuplicateIds::Keep => by_id.get(id.as_str()).copied(),
        DuplicateIds::Skip => by_id.remove(id.as_str()),
    }))
}

const ARKHUB_MISSION_COIN_ITEM: &str = "act1arkhub_token_seal";

// 仅同步已有的枢纽活动币和商店余额，避免在领取时凭空创建活动状态。
fn sync_arkhub_mission_coin(state: &mut PlayerState, rewards: &[RewardBundle]) -> RuleResult {
    let Some(seal) = rewards
        .iter()
        .find(|reward| reward.id == ARKHUB_MISSION_COIN_ITEM && reward.count > 0)
    else {
        return Ok(());
    };
    let paths: [&[&str]; 2] = [
        &["activity", "ARK_HUB", "act1arkhub", "coin"],
        &["tshop", "shop_act1arkhub", "coin"],
    ];
    for path in paths {
        if !state.contains(path) {
            continue;
        }
        let current = state.get_i64(path).or_internal("枢纽活动币余额格式无效")?;
        state.set_i64(path, current.saturating_add(seal.count))?;
    }
    Ok(())
}

// 特勤节点任务与活动任务不在 mission_table。前者只标记已领取，节点奖励由 SpecialOperatorUnlockNode 处理。
pub(super) fn confirm_data_only_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> RuleResult {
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
    let group = some_or!(activity_group(pkg, &meta.mission_group), return Ok(()));
    confirm_loaded_activity_mission(state, pkg, now, &meta, &group, out)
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
    if id == crate::autochess::data::ACTIVITY_ID || crate::autochess::data::is_legacy_activity(id) {
        let granted = confirm_activity_missions(state, pkg, now, id, ActivityClaim::Single(&meta.id))?;
        append_granted(out, granted.items, granted.reward_items);
        out.changed |= granted.changed;
        return Ok(());
    }
    match id {
        crate::act5d0::ORIGINAL | crate::act5d0::RERUN => {
            return act5d0_claims::claim(state, pkg, now, meta, group, out);
        }
        main_buff::ID => return main_buff::claim_one(state, pkg, now, meta, group, out),
        crate::halfidle::ID => return halfidle_claims::claim_one(state, pkg, now, meta, group, out),
        _ => {}
    }
    if let Some(edition) = dtnext_rules_core::mission::collection::editions(pkg)
        .iter().find(|edition| edition.id == id)
    {
        return collection::confirm_mission(state, pkg, now, edition, meta, out);
    }
    if is_boss_rush(pkg, id) {
        return boss_rush::confirm_mission(state, pkg, now, meta, group, out);
    }
    if crate::multiplay_v3::is_activity(pkg, id) {
        return multiplay_v3::confirm_mission(state, pkg, now, meta, group, out);
    }
    if id == crate::multiplay::ID {
        return multiplay::claim_one(state, pkg, now, meta, group, out);
    }
    if matches!(id, crate::act11d0::ORIGINAL | crate::act11d0::RERUN) {
        return act11d0_claims::claim(state, pkg, now, meta, group, out);
    }
    let stage_activity = StageMissionActivity::for_edition(id);
    if let Some(activity) = stage_activity {
        if !activity.can_refresh_for_claim(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= stage_clear::refresh_mission(state, pkg, meta)?;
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
        crate::act54side::ID => crate::act54side::entered(state),
        crate::act32side::ID => crate::act32side::unlocked(state),
        crate::act36side::ID => crate::act36side::entered(state),
        crate::act45side::ID => crate::act45side::entered(state),
        crate::arkodc::ACTIVITY_ID => act53side::claim_open(state, pkg, now),
        _ if collab => crate::act24side::entered(state),
        _ if volcano => crate::act27side::event::entered(state),
        _ if gunsmith => act42side::claim_open(state, pkg, now, id),
        _ if informant => act44side::entry_unlocked(state),
        _ => true,
    };
    if !available {
        return Ok(());
    }
    out.changed |= match id {
        crate::act54side::ID => stage_records::refresh_capped(state, pkg, meta)?,
        crate::act32side::ID | crate::act36side::ID => stage_records::update_cumulative(state, pkg, meta, None)?,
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
        _ if gunsmith || informant => stage_clear::refresh_mission(state, pkg, meta)?,
        _ => false,
    };
    if !claimable_progress(state, pkg, meta)
        || (siracusano && !act21side::unlocked(state))
        || (tuning && !stage_cleared(state, "main_01-10"))
        || (lone_trail && !crate::act25side::content::stage_clear(state, crate::act25side::content::ENTRY_STAGE))
    {
        return Ok(());
    }
    let rewards = payout::rewards(state, pkg, meta, generic_act9d0)?;
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    out.changed = true;
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty)?;
    let grants_character = || rewards.iter().any(|reward| reward.item_type == "CHAR");
    match id {
        crate::act45side::ID if grants_character() => {
            settle_activity_medals(state, pkg, now, ActivityScope::Act45SideCharacter)?;
        }
        crate::act24side::COLLAB_SEQUEL if grants_character() => {
            crate::medal_progress::refresh_medals(state, pkg, now)?;
        }
        crate::act54side::ID if grants_character() => {
            crate::system_push::settle_activity_medals(state, pkg, now, id)?;
        }
        crate::multiplay_verify2::ID => {
            crate::system_push::settle_activity_medals(state, pkg, now, id)?;
        }
        crate::act32side::ID if rewards.iter().any(|r| r.id == "char_4126_fuze" && r.item_type == "CHAR") => {
            settle_activity_medals(state, pkg, now, ActivityScope::Act32SideRecruitment)?;
        }
        _ => {}
    }
    if collab {
        refresh_act24side_missions(state, pkg, id, now)?;
    }
    if volcano {
        settle_activity_medals(state, pkg, now, ActivityScope::Volcano)?;
    }
    if crate::act13d5::is_edition(id) {
        settle_activity_medals(state, pkg, now, ActivityScope::CasimirProgress)?;
    }
    sync_arkhub_mission_coin(state, &rewards)?;
    complete_rewardless_activity_group(state, id, group)?;
    if id == crate::arkodc::ACTIVITY_ID
        && (grants_character() || state.get_i64(&["mission", "missionGroups", id]) == Some(1))
    {
        let medal_group = pkg.record(ACTIVITY_TABLE, "BasicInfo", id)
            .and_then(|activity| activity.str("MedalGroupId"));
        let medals = crate::medal_progress::settle_medal_group(state, pkg, now, medal_group)?;
        crate::system_push::enqueue_medals(state, medals)?;
    }
    let scope = match stage_activity {
        _ if siracusano => ActivityScope::Siracusano,
        _ if dorothy => ActivityScope::Act19Side,
        _ if lone_trail => ActivityScope::LoneTrail,
        _ if tuning => ActivityScope::Tuning,
        Some(StageMissionActivity::Firework) => ActivityScope::Firework,
        Some(StageMissionActivity::Rebuild) => ActivityScope::Act46SideMissions,
        _ if gunsmith => ActivityScope::Gunsmith,
        _ if informant => ActivityScope::Act44SideMissions,
        _ => return Ok(()),
    };
    settle_activity_medals(state, pkg, now, scope)?;
    Ok(())
}
