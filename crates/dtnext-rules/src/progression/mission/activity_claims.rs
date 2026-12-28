use dtnext_rules_core::some_or;
use dtnext_rules_core::activity::{is_boss_rush, main_entry_cleared};
use dtnext_rules_core::mission::{claim_status, ClaimGate, MissionStatus};
use super::*;
use crate::reward_claim::Selection;
use crate::activities::missions::{act11d0, halfidle, stage_records};
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;

mod act11d0_claims {
    use super::*;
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
        let rewards = activity_rewards(state, pkg, meta)?;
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
        for meta in requested_missions(ID, claim, &group, &missions) {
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

        crate::grant::record_item(&mut out.items, &mut out.reward_items, reward.clone());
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
        for meta in requested_missions(event::ID, claim, &group, &missions) {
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
                .any(|item| item.id == reward.id && item.item_type == reward.item_type && item.count >= reward.count)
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

fn activity_rewards(
    state: &mut PlayerState,
    package: &Package,
    meta: &MissionDef,
) -> RuleResult<Vec<RewardBundle>> {
    // 愚人号任务解锁宝箱，奖励在开箱时单独结算。
    RuleError::internal_if(
        meta.rewards.is_empty()
            && !matches!(meta.mission_group.as_str(), crate::act17side::ORIGINAL | crate::act17side::REISSUE),
        "活动任务缺少奖励定义",
    )?;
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

fn uses_racing_activity_group(pkg: &Package, activity_id: &str) -> bool {
    pkg.activity_info(activity_id)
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
    let open = if let Some(activity) = StageMissionActivity::for_edition(activity_id) {
        activity.open_edition(state, pkg, now, true) == Some(activity_id)
    } else {
        match activity_id {
            crate::default_activity::ID => return default_activity_claims::confirm(state, pkg, now, claim),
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
                crate::act11d0::edition_at(pkg, now, true) == Some(activity_id) && act11d0::unlocked(state)
            }
            id if act19side::is_edition(id) => act19side::claim_open(state, pkg, now, id),
            id if uses_racing_activity_group(pkg, id) => true,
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
            crate::arkodc::ACTIVITY_ID | crate::act54side::ID => true,
            crate::act55side::ID => return act55side_claims::confirm(state, pkg, now, claim),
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
) -> impl Iterator<Item = &'a MissionDef> {
    let selection = match Selection::missions(activity_id, claim) {
        Selection::All => Selection::List(&group.mission_ids),
        selection => selection,
    };
    selection.in_request_order(missions.iter().map(|meta| (meta.id.as_str(), meta)))
        .map(|(_, meta)| meta)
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
        crate::act54side::ID | crate::act32side::ID | crate::act36side::ID | crate::act45side::ID => {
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
        || ((siracusano || tuning || lone_trail) && !main_entry_cleared(state))
    {
        return Ok(());
    }
    let rewards = activity_rewards(state, pkg, meta)?;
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
        let medal_group = pkg.activity_info(id)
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
