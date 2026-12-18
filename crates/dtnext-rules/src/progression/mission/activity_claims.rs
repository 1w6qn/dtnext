//! 活动任务领取分派与活动专属奖励结算。

use super::*;

mod act11d0_claims;
mod act21side_claims;
mod act24side_claims;
mod act55side_claims;
mod act5d0_claims;
mod default_activity_claims;
mod halfidle_claims;

pub enum ActivityClaim<'a> {
    Single(&'a str),
    List(&'a [String]),
    Group(&'a str),
}

fn uses_racing_activity_group(pkg: &Package, activity_id: &str) -> bool {
    pkg.record(ACTIVITY_TABLE, "BasicInfo", activity_id)
        .and_then(|activity| pkg.enum_name("enum__Torappu_ActivityType", activity.i64("Type")?))
        == Some("TYPE_ACT20SIDE")
}

pub fn confirm_activity_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    if let Some(activity) = StageMissionActivity::for_edition(activity_id) {
        if activity.open_edition(state, pkg, now, true) != Some(activity_id) {
            return Ok(MissionOutcome::default());
        }
        return confirm_activity_group(state, pkg, now, activity_id, claim);
    }
    let (open, duplicates) = match activity_id {
        crate::default_activity::ID => return default_activity_claims::confirm(state, pkg, now, claim),
        mission_only::ID => return mission_only::confirm(state, pkg, now, claim),
        main_buff::ID => return main_buff::claim(state, pkg, now, claim),
        crate::act5d0::ORIGINAL | crate::act5d0::RERUN => {
            return act5d0_claims::confirm(state, pkg, now, activity_id, claim)
        }
        crate::interlock::ID => return interlock::claim(state, pkg, now, claim),
        crate::multiplay::ID => return multiplay::claim(state, pkg, now, claim),
        crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
            return act11d0_claims::confirm_wolumonde_missions(state, pkg, now, activity_id, claim)
        }
        id if act19side::is_edition(id) => (act19side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        id if uses_racing_activity_group(pkg, id) => (true, DuplicateIds::Skip),
        crate::act21side::ORIGINAL | crate::act21side::RERUN => {
            return act21side_claims::confirm_siracusano_missions(state, pkg, now, activity_id, claim)
        }
        id if act25side::is_edition(id) => (act25side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        id if act24side::is_edition(id) => {
            return act24side_claims::confirm_act24side_missions(state, pkg, now, id, claim)
        }
        crate::act27side::ORIGINAL | crate::act27side::RERUN => (true, DuplicateIds::Keep),
        id if act29side::is_edition(id) => (act29side::claim_open(state, pkg, now, id), DuplicateIds::Skip),
        crate::act32side::ID => (act32side::claim_open(state, pkg, now), DuplicateIds::Skip),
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
        crate::halfidle::ID => return halfidle_claims::confirm(state, pkg, now, claim),
        crate::arkodc::ACTIVITY_ID | crate::act54side::ID => (true, DuplicateIds::Skip),
        crate::act55side::ID => return act55side_claims::confirm(state, pkg, now, claim),
        crate::mainline_bp::ID => return crate::mainline_bp::claim_missions(state, pkg, now, claim),
        id if crate::mainss::is_activity(pkg, id) => {
            (mainss::claim_open(state, pkg, now, id), DuplicateIds::Keep)
        }
        id if collection::is_activity(pkg, id) => return collection::confirm(state, pkg, now, id, claim),
        id if crate::boss_rush::is_activity(pkg, id) => {
            return boss_rush::confirm(state, pkg, now, id, claim)
        }
        id if crate::act9d0::is_activity(pkg, id) => {
            (act9d0::claim_open(state, pkg, now, id), DuplicateIds::Skip)
        }
        id if crate::multiplay_v3::is_activity(pkg, id) => {
            return multiplay_v3::confirm(state, pkg, now, id, claim)
        }
        crate::multiplay_verify2::ID => return multiplay_verify2::confirm(state, pkg, now, claim),
        _ => return Ok(MissionOutcome::default()),
    };
    if !open {
        return Ok(MissionOutcome::default());
    }
    confirm_activity_ids(state, pkg, now, activity_id, claim, duplicates)
}

pub(super) fn confirm_activity_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    confirm_activity_ids(state, pkg, now, activity_id, claim, DuplicateIds::Skip)
}

pub(super) enum DuplicateIds {
    Keep,
    Skip,
}

pub(super) fn confirm_activity_ids(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
    duplicates: DuplicateIds,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(activity_id, claim, &group, &mut one) {
        if matches!(duplicates, DuplicateIds::Skip) && !seen.insert(id) {
            continue;
        }
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(super) fn activity_claim_ids<'a>(
    activity_id: &str,
    claim: ActivityClaim<'a>,
    group: &'a GroupDef,
    one: &'a mut [String; 1],
) -> &'a [String] {
    match claim {
        ActivityClaim::Single(id) => {
            one[0] = id.to_owned();
            one
        }
        ActivityClaim::List(ids) => ids,
        ActivityClaim::Group(id) if id == activity_id => &group.mission_ids,
        ActivityClaim::Group(_) => &[],
    }
}

/// 枢纽活动（ARK_HUB）任务奖励的枢纽币 id：领取时同步累加枢纽币与对应商店币。
const ARKHUB_MISSION_COIN_ITEM: &str = "act1arkhub_token_seal";

/// 活动任务的枢纽币同步（对齐参考实现 arkhubSyncMissionCoin）。
///
/// 领取奖励含 `act1arkhub_token_seal` 时，同步累加 `activity.ARK_HUB.act1arkhub.coin`
/// 与 `tshop.shop_act1arkhub.coin`（仅当存档里已有该子树时才写，避免凭空造活动状态）。
fn sync_arkhub_mission_coin(state: &mut PlayerState, rewards: &[RewardBundle]) -> Result<(), RuleError> {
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
        if !state.contains(&path) {
            continue;
        }
        let current = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, current.saturating_add(seal.count))?;
    }
    Ok(())
}
/// 领取「不在 mission_table 里」的两类任务（对齐参考实现 confirmMission 的兜底分支）。
///
/// - 特勤干员任务（SpecialOperatorTable.NodeUnlockMissionData）：确认只把存档条目置为
///   已领取（state=3），不发奖励——节点解锁由客户端 SpecialOperatorUnlockNode 驱动，
///   任务本身没有 rewards 字段；
/// - 活动任务（ActivityTable.MissionData，如 1arkhubActivity_* / 53sideActivity_*）：
///   发 MissionData.Rewards 并置 state=3；已领取时静默返回（state=3 兼作防重复标记，
///   与 mission_table 任务一致）。
///
/// 两者都必须有已接取的存档节点、非空满进度，并通过表中前置/关卡条件。
/// 本模块不为缺少事件源的活动伪造进度，也不凭一个已知任务 id 创建已领取节点。
pub(super) fn confirm_data_only_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    if let Some(meta) = special_operator_mission(pkg, mission_id) {
        if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
            || !special_training_completed(state, pkg, &meta.mission_group, mission_id)
            || !conditions_met(state, pkg, &meta)
            || !owned_special_operators(state, pkg).contains(&meta.mission_group)
        {
            return Ok(());
        }
        let key = [
            "mission",
            "missions",
            SPECIAL_OPERATOR_MISSION_TYPE,
            mission_id,
            "state",
        ];
        state.set_i64(&key, MISSION_STATE_CLAIMED)?;
        out.changed = true;
        return Ok(());
    }
    let Some(meta) = activity_mission(pkg, mission_id) else {
        return Ok(());
    };
    if matches!(
        meta.mission_group.as_str(),
        "act13side" | "act13sre" | crate::mainline_bp::ID
    ) {
        return Ok(());
    }
    let Some(group) = activity_group(pkg, &meta.mission_group) else {
        return Ok(());
    };
    confirm_loaded_activity_mission(state, pkg, now, &meta, &group, out, v2)
}

pub(super) fn confirm_loaded_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    if meta.mission_group == crate::autochess::data::ACTIVITY_ID
        || crate::autochess::data::is_legacy_activity(&meta.mission_group)
    {
        let granted = confirm_activity_missions(
            state,
            pkg,
            now,
            &meta.mission_group,
            ActivityClaim::Single(&meta.id),
        )?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed |= granted.changed;
        return Ok(());
    }
    if matches!(
        meta.mission_group.as_str(),
        crate::act5d0::ORIGINAL | crate::act5d0::RERUN
    ) {
        return act5d0_claims::claim(state, pkg, now, meta, group, out);
    }
    if meta.mission_group == main_buff::ID {
        return main_buff::claim_one(state, pkg, now, meta, group, out);
    }
    if meta.mission_group == crate::halfidle::ID {
        return halfidle_claims::claim_one(state, pkg, now, meta, group, out);
    }
    if collection::is_activity(pkg, &meta.mission_group) {
        return collection::confirm_mission(state, pkg, now, meta, out);
    }
    if crate::boss_rush::is_activity(pkg, &meta.mission_group) {
        return boss_rush::confirm_mission(state, pkg, now, meta, group, out);
    }
    let generic_act9d0 = crate::act9d0::is_activity(pkg, &meta.mission_group)
        && !crate::act9d0::custom_edition(&meta.mission_group);
    if generic_act9d0 && activity_reward_window_open(state, pkg, now, meta, group) {
        let playing = crate::act9d0::playing(pkg, &meta.mission_group, now);
        out.changed |= act9d0::update_mission(state, pkg, meta, playing, None)?;
    }
    if crate::multiplay_v3::is_activity(pkg, &meta.mission_group) {
        return multiplay_v3::confirm_mission(state, pkg, now, meta, group, out, v2);
    }
    if meta.mission_group == crate::multiplay::ID {
        return multiplay::claim_one(state, pkg, now, meta, group, out, v2);
    }
    let is_multiplay_verify2 = meta.mission_group == crate::multiplay_verify2::ID;
    if is_multiplay_verify2 {
        if !multiplay_verify2::available(state, pkg, now)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        let Some(changed) = multiplay_verify2::update_mission(state, pkg, meta)? else {
            return Ok(());
        };
        out.changed |= changed;
    }
    if crate::mainss::is_activity(pkg, &meta.mission_group) {
        if !crate::mainss::entered(state)
            || state.get_i64(&["mission", "missionGroups", &meta.mission_group]) == Some(1)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        // 关卡存档没有通关时间，兑换期只能领取活动期已经记录的进度。
        if crate::mainss::playing(pkg, &meta.mission_group, now) {
            out.changed |= mainss::update_mission(state, pkg, meta, now)?;
        }
    }
    let mission_id = meta.id.as_str();
    let is_mission_only = meta.mission_group == mission_only::ID;
    if is_mission_only
        && (!mission_only::reward_open(pkg, now) || !mission_only::objective_complete(state, meta))
    {
        return Ok(());
    }
    let is_act54side = meta.mission_group == crate::act54side::ID;
    if is_act54side {
        if !crate::act54side::entered(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act54side::refresh_mission(state, pkg, meta)?;
    }
    let is_act32side = meta.mission_group == crate::act32side::ID;
    if is_act32side {
        if !crate::act32side::unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act32side::update_mission(state, pkg, meta, None)?;
    }
    if meta.mission_group == crate::act36side::ID {
        if !crate::act36side::entered(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act36side::update_mission(state, pkg, meta, None)?;
    }
    let is_act24side = act24side::is_edition(&meta.mission_group);
    let is_act27side = crate::act27side::is_activity(&meta.mission_group);
    if meta.mission_group == crate::act45side::ID {
        if !crate::act45side::entered(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act45side::update(state, pkg, meta)?;
    }
    if is_act24side {
        if !crate::act24side::entered(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act24side::update_mission(state, pkg, meta, None)?;
    }
    if is_act27side {
        if !crate::act27side::event::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act27side::update(state, pkg, meta, None)?;
    }
    if crate::act13d5::is_edition(&meta.mission_group)
        && activity_reward_window_open(state, pkg, now, meta, group)
    {
        out.changed |= update_act13d5_mission(state, pkg, meta, None)?;
    }
    let is_act19side = act19side::is_edition(&meta.mission_group);
    if is_act19side {
        if !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act19side::update_mission(state, pkg, meta, None)?;
    }
    let is_act53side = meta.mission_group == crate::arkodc::ACTIVITY_ID;
    if is_act53side {
        if !act53side::claim_open(state, pkg, now)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        let Some(changed) = act53side::refresh_mission(state, pkg, meta)? else {
            return Ok(());
        };
        out.changed |= changed;
    }
    let is_act29side = act29side::is_edition(&meta.mission_group);
    if is_act29side {
        out.changed |= act29side::refresh_claim(state, pkg, now, meta, group)?;
    }
    if v2
        && matches!(
            meta.mission_group.as_str(),
            crate::act11d0::ORIGINAL | crate::act11d0::RERUN
        )
    {
        return act11d0_claims::claim(state, pkg, now, meta, group, out);
    }
    if act20side::is_edition(&meta.mission_group) {
        out.changed |= act20side::refresh_claim(state, pkg, now, meta, group)?;
    }
    let siracusano = matches!(
        meta.mission_group.as_str(),
        crate::act21side::ORIGINAL | crate::act21side::RERUN
    );
    let lone_trail = act25side::is_edition(&meta.mission_group);
    let stage_activity = StageMissionActivity::for_edition(&meta.mission_group);
    if let Some(activity) = stage_activity {
        if !activity.can_refresh_for_claim(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= stage_clear::refresh_mission(state, pkg, meta)?;
    }
    let gunsmith = matches!(
        meta.mission_group.as_str(),
        crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN
    );
    if gunsmith {
        if !act42side::claim_open(state, pkg, now, &meta.mission_group)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act42side::refresh_mission(state, pkg, meta)?;
    }
    let informant = act44side::is_edition(&meta.mission_group);
    if informant {
        if !act44side::entry_unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act44side::refresh_mission(state, pkg, meta)?;
    }
    if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
        || !activity_reward_window_open(state, pkg, now, meta, group)
        || ((siracusano || is_act29side) && stage_state(state, "main_01-10") < 2)
        || (lone_trail
            && !crate::act25side::content::stage_clear(state, crate::act25side::content::ENTRY_STAGE))
    {
        return Ok(());
    }
    let rewards = if generic_act9d0 {
        std::borrow::Cow::Owned(act9d0::claim_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::default_activity::ID {
        std::borrow::Cow::Owned(default_activity::rewards(meta))
    } else if siracusano {
        std::borrow::Cow::Owned(act21side::claim_rewards(state, pkg, meta)?)
    } else if is_act19side {
        std::borrow::Cow::Owned(act19side::claim_rewards(state, pkg, meta)?)
    } else if lone_trail {
        std::borrow::Cow::Owned(act25side::claim_rewards(state, pkg, meta)?)
    } else if is_act29side {
        std::borrow::Cow::Owned(act29side::claim_rewards(state, pkg, meta)?)
    } else if gunsmith {
        std::borrow::Cow::Owned(act42side::claim_rewards(state, pkg, meta)?)
    } else if is_mission_only {
        std::borrow::Cow::Owned(mission_only::task_rewards(pkg, meta)?)
    } else if meta.mission_group == act44side::RERUN {
        std::borrow::Cow::Owned(act44side::rerun_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::act13d5::RERUN {
        std::borrow::Cow::Owned(
            meta.rewards
                .iter()
                .cloned()
                .flat_map(|reward| crate::template_shop::casimir_rerun_rewards(pkg, state, reward))
                .collect(),
        )
    } else if matches!(
        meta.mission_group.as_str(),
        crate::act20side::RERUN | crate::act27side::RERUN | crate::act38side::RERUN | crate::act46side::RERUN
    ) {
        let mut grants = Vec::new();
        for reward in &meta.rewards {
            if reward.item_type == "FURN" {
                grants.extend(dtnext_rules_core::reward::replicate_furniture(
                    state,
                    pkg,
                    &meta.mission_group,
                    reward,
                )?);
            } else {
                grants.push(reward.clone());
            }
        }
        std::borrow::Cow::Owned(grants)
    } else {
        std::borrow::Cow::Borrowed(meta.rewards.as_slice())
    };
    mark_claimed(state, ACTIVITY_MISSION_TYPE, mission_id)?;
    out.changed = true;
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty, v2 || is_act53side)?;
    if meta.mission_group == crate::act45side::ID && rewards.iter().any(|reward| reward.item_type == "CHAR") {
        crate::medal_progress::settle_act45side_character_medal(state, pkg, now)?;
    }
    if meta.mission_group == crate::act24side::COLLAB_SEQUEL
        && rewards.iter().any(|reward| reward.item_type == "CHAR")
    {
        crate::medal_progress::refresh_medals(state, pkg, now)?;
    }
    if is_act54side && rewards.iter().any(|reward| reward.item_type == "CHAR") {
        crate::system_push::settle_activity_medals(state, pkg, now, crate::act54side::ID)?;
    }
    if is_multiplay_verify2 {
        crate::system_push::settle_activity_medals(state, pkg, now, crate::multiplay_verify2::ID)?;
    }
    if is_act32side
        && rewards
            .iter()
            .any(|reward| reward.id == "char_4126_fuze" && reward.item_type == "CHAR")
    {
        crate::medal_progress::settle_act32side_recruitment_medal(state, pkg, now)?;
    }
    if is_act24side {
        refresh_act24side_missions(state, pkg, &meta.mission_group, now)?;
    }
    if is_act27side {
        crate::medal_progress::settle_volcano_medals(state, pkg, now)?;
    }
    if crate::act13d5::is_edition(&meta.mission_group) {
        crate::medal_progress::settle_casimir_progress_medals(state, pkg, now)?;
    }
    sync_arkhub_mission_coin(state, &rewards)?;
    complete_rewardless_activity_group(state, &meta.mission_group, group)?;
    if is_act53side
        && (rewards.iter().any(|reward| reward.item_type == "CHAR")
            || state.get_i64(&["mission", "missionGroups", &meta.mission_group]) == Some(1))
    {
        let medal_group = pkg
            .record(ACTIVITY_TABLE, "BasicInfo", &meta.mission_group)
            .and_then(|activity| activity.str("MedalGroupId"));
        let medals = crate::medal_progress::settle_activity_medal_group(state, pkg, now, medal_group)?;
        crate::system_push::enqueue_medals(state, medals)?;
    }
    if siracusano {
        crate::medal_progress::settle_siracusano_medals(state, pkg, now)?;
    }
    if is_act19side {
        crate::medal_progress::settle_act19side_medals(state, pkg, now)?;
    }
    if lone_trail {
        crate::medal_progress::settle_lone_trail_medals(state, pkg, now)?;
    }
    if is_act29side {
        crate::medal_progress::settle_tuning_medals(state, pkg, now)?;
    }
    if let Some(activity) = stage_activity {
        match activity {
            StageMissionActivity::Firework => crate::medal_progress::settle_firework_medals(state, pkg, now)?,
            StageMissionActivity::Rebuild => {
                crate::medal_progress::settle_act46side_mission_medals(state, pkg, now)?
            }
        }
    }
    if gunsmith {
        crate::medal_progress::settle_gunsmith_medals(state, pkg, now)?;
    }
    if informant {
        crate::medal_progress::settle_act44side_mission_medals(state, pkg, now)?;
    }
    Ok(())
}
