mod growth_events;
pub(crate) use growth_events::char_growth;
use growth_events::{events, faction};

mod claim_evaluation;
use claim_evaluation::{claims, evaluation};

// 超额进度在状态回算后仍需保留。不同任务模板的目标参数位置由 target_of 统一判断。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_state::ObjectStamp;
use dtnext_rules_core::reward::merge_item;
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER,
};

mod battle {
    use super::*;
    use ProgressUpdate::{Accumulate, Maximum};

    fn contains_stage(meta: &MissionDef, stage_id: &str) -> bool {
        param_at(meta, 1).split('^').any(|id| id == stage_id)
    }

    /// 战斗结算按退款后的净消耗累计理智。
    pub fn on_cost_ap(state: &mut PlayerState, pkg: &Package, ap: i64) -> RuleResult<usize> {
        add_progress(state, pkg, MissionTemplate::CostAp, ap)
    }

    fn periodic(meta: &MissionDef) -> bool {
        matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE)
    }

    pub(crate) fn advance_battle(
        state: &mut PlayerState,
        pkg: &Package,
        ctx: &BattleMissionCtx,
        main_boss_kills: impl Fn() -> i64,
        rules: &MissionRules,
    ) -> RuleResult<usize> {
        let mut event = MissionExecutor::new(state, pkg).excluding(rules.external_progress);
        let mut touched = 0;
        let rank = ctx.complete_state;
        let passed = rank >= 2;
        let meets_rank = |meta: &MissionDef| rank >= int_or(param_at(meta, 2), 2);
        touched += event.apply(MissionTemplate::CompleteStage, |_, meta| {
            let hit = match (ctx.is_practice, param_at(meta, 0)) {
                (true, "3") => passed,
                (false, "0") => passed && contains_stage(meta, &ctx.stage_id),
                (false, "2") => rank >= int_or(param_at(meta, 1), 2),
                (false, "4") => rank >= 3 && ctx.stage_id.contains("#f#"),
                _ => false,
            };
            hit.then_some(Accumulate(1))
        })?;
        if ctx.is_practice {
            return Ok(touched);
        }

        // 代理指挥+只提交一场战报，日周常使用已经扣除接管、降档的成功场数。
        let runs = |meta: &MissionDef| if periodic(meta) { ctx.complete_times.max(1) } else { 1 };
        if passed {
            touched += event.apply(MissionTemplate::CompleteMainStage, |_, meta| {
                (param_at(meta, 1) == ctx.stage_id).then_some(Accumulate(1))
            })?;
        }
        touched += event.apply(MissionTemplate::CompleteAnyStage, |_, meta| {
            (meets_rank(meta) && contains_stage(meta, &ctx.stage_id))
                .then_some(Accumulate(1))
        })?;
        touched += event.apply(MissionTemplate::CompleteStageAnyType, |_, meta| {
            meets_rank(meta).then(|| Accumulate(runs(meta)))
        })?;
        for (template, hit) in [
            (MissionTemplate::StageWithAssistChar, passed && ctx.assist_friend),
            (MissionTemplate::StageWithReplay, ctx.is_replay),
            (MissionTemplate::TakeOverReplay, ctx.auto_replay_cancelled),
            (MissionTemplate::CompleteCampaign, passed && ctx.campaign),
        ] {
            if hit {
                touched += event.apply(template, |_, _| Some(Accumulate(1)))?;
            }
        }

        let mut boss_kills = None;
        touched += event.apply(MissionTemplate::StageWithEnemyKill, |_, meta| {
            if periodic(meta) && meta.param.len() == 2 {
                return (passed).then(|| {
                    let count = boss_kills.get_or_insert_with(&main_boss_kills);
                    Accumulate(count.saturating_mul(runs(meta)))
                });
            }
            // 两参数表示任意关，带关卡列表的变体只统计列表内的单场最高击杀。
            (!param_at(meta, 1).contains('_') || contains_stage(meta, &ctx.stage_id))
                .then_some(Maximum(ctx.kills))
        })?;
        touched += event.apply(MissionTemplate::BattleWithEnemyKill, |_, meta| {
            contains_stage(meta, &ctx.stage_id).then_some(Maximum(ctx.kills))
        })?;
        touched += event.apply(MissionTemplate::EnemyKillInAnyStage, |_, meta| {
            meets_rank(meta)
                .then(|| Accumulate(ctx.kills.saturating_mul(runs(meta))))
        })?;
        if passed {
            touched += unlock_ready_missions(state, pkg, rules)?;
            touched += sync_sub_missions(state, pkg)?;
        }
        Ok(touched)
    }
}


mod special_operator;

use dtnext_rules_core::mission::{
    GroupDef, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED, MissionDef, MissionOutcome,
    PeriodRewardDef, add_progress, add_progress_branch, daily_mission_group,
    load_group,
    begin_period_reset, conditions_met, first_progress, group_unlocked, int_or,
    meta_from_record, meta_of, mission_index, mission_node, param_at,
    period_rewards_for_group, periodic_predecessor, MissionTarget, progress_full,
    saved_value, set_node, state_of, state_path, target_of, write_node,
    MissionExecutor, MissionTemplate, MissionIndex, ProgressUpdate, RewardPeriod, SubGroup, tracking,
    LAST_REFRESH_PATH, MISSION_TABLE, SPECIAL_OPERATOR_MISSION_TYPE, WEEKLY_MISSION_TYPE,
};
pub use battle::on_cost_ap;
use dtnext_rules_core::mission::{BattleMissionCtx, ensure_group_marker};
pub(crate) use battle::advance_battle;
pub(crate) use claims::{claim_reward, confirm_group, confirm_standard, exchange_rewards, ClaimReward, PeriodClaim};
pub use dtnext_rules_core::mission::on_diy_comfort;
pub(crate) use evaluation::evaluate_value;
pub use events::{on_set_assist_char_list, on_char_upgrade, on_evolve_char};
pub(crate) use events::refresh_growth_counts;
use faction::completed_power_count;
pub(crate) use faction::power_ids_of;
pub use faction::on_gain_team_char;
use special_operator::{
    active_special_operator_weekly, seed_special_operator, seed_special_operator_weekly,
    special_operator_board_unlocked,
};
pub(crate) use special_operator::{
    on_rlv2_settled, on_special_board_stage_clear, owned_special_operators, special_operator_mission, special_training_completed,
    sync_special_training, sync_special_weekly,
};

pub(crate) struct MissionRules {
    pub external_progress: fn(&Package, &MissionDef) -> bool,
    pub grant: fn(
        &mut PlayerState, &Package, i64, &[RewardBundle], &mut MissionOutcome, &str,
    ) -> RuleResult,
}

const NEWBIE_SUB_GROUP: &str = "sub_g_1";
/// 特勤干员周任务桶名（独立于 MissionGroups 周期组，来自 SoCharMissionGroupInfo）。
pub(super) const SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE: &str = "SPECIAL_OPERATOR_WEEKLY";
/// 官服同一会话内连续同步时，名片的最后在线时间保持不变。
const LAST_ONLINE_PATH: [&str; 2] = ["status", "lastOnlineTs"];
/// 客户端战斗加密 key 字段：官服存档里恒等于 lastOnlineTs（登录时刻），会话内同步不推进。
const PUSH_FLAGS_STATUS_PATH: [&str; 2] = ["pushFlags", "status"];
// 实测会话内连续同步不刷新，隔夜重登刷新。60 秒沿用参考实现，官服阈值未知。
const SESSION_GAP_SECONDS: i64 = 60;

fn group_tasks_claimed(state: &mut PlayerState, pkg: &Package, group: &GroupDef) -> bool {
    let index = mission_index(pkg);
    !group.mission_ids.is_empty() && group.mission_ids.iter().all(|id| {
        index.definition(id).is_some_and(|meta| state_of(state, &meta.ty, id) == MISSION_STATE_CLAIMED)
    })
}

/// 没有独立组奖励的组，在组内所有任务领取后自动完成；有奖励的 GUIDE 组仍须显式领奖。
fn complete_rewardless_group(
    state: &mut PlayerState,
    pkg: &Package,
    group_id: &str,
) -> RuleResult<bool> {
    let group = some_or!(load_group(pkg, group_id), return Ok(false));
    if !group.rewards.is_empty() || !group_tasks_claimed(state, pkg, &group) {
        return Ok(false);
    }
    Ok(state.set_i64(&["mission", "missionGroups", group_id], 1)?)
}

#[derive(Default)]
struct GroupRefreshIndex {
    rewardless: Vec<RewardlessGroup>,
    weekly: std::collections::BTreeMap<String, GroupDef>,
    main_ids: Vec<String>,
    main_roots: Vec<(String, GroupDef)>,
    guide_following: HashMap<String, Vec<(String, GroupDef)>>,
}

struct RewardlessGroup {
    id: String,
    members: Vec<(String, String)>,
}

fn group_refresh_index(pkg: &Package) -> Arc<GroupRefreshIndex> {
    pkg.cached_projection(|| {
        let mut index = GroupRefreshIndex::default();
        for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
            let Some(group) = load_group(pkg, &id) else { continue };
            if group.rewards.is_empty() && !group.mission_ids.is_empty() {
                let members = group.mission_ids.iter()
                    .map(|task| meta_of(pkg, task).map(|meta| (meta.ty, task.clone())))
                    .collect::<Option<Vec<_>>>();
                if let Some(members) = members {
                    index.rewardless.push(RewardlessGroup { id: id.clone(), members });
                }
            }
            if group.ty == "GUIDE" {
                index.guide_following.entry(group.pre_mission_group.clone()).or_default().push((id, group));
            } else if group.ty == WEEKLY_MISSION_TYPE {
                index.weekly.insert(id, group);
            } else if group.ty == "MAIN" {
                index.main_ids.push(id.clone());
                if group.pre_mission_group.is_empty() {
                    index.main_roots.push((id, group));
                }
            }
        }
        index
    })
}

/// 导入旧档可能已有全部领取状态，却缺少无奖励组完成标记。只补标记，不补发奖励。
fn repair_completed_groups(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
    let mut touched = 0;
    for group in &group_refresh_index(pkg).rewardless {
        let path = ["mission", "missionGroups", &group.id];
        if state.get_i64(&path) != Some(1)
            && group.members.iter().all(|(ty, id)| state_of(state, ty, id) == MISSION_STATE_CLAIMED)
            && state.set_i64(&path, 1)?
        {
            touched += 1;
        }
    }
    Ok(touched)
}

fn refresh_mission(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> RuleResult<bool> {
    ProgressUpdate::reconcile(state, pkg, meta, evaluate_value)
}

fn seed_mission(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> RuleResult<usize> {
    let active = conditions_met(state, pkg, meta);
    let status = if active { MISSION_STATE_ACTIVE } else { MISSION_STATE_LOCKED };
    let created = set_node(state, meta, status, target_of(meta), 0)?;
    if active {
        refresh_mission(state, pkg, meta)?;
    }
    Ok(usize::from(created))
}

fn ensure_group(state: &mut PlayerState, pkg: &Package, group: &str) -> RuleResult<usize> {
    // 已完成组的任务可能已在历史清理/导入时移除；完成标记阻止重新生成可领奖节点。
    if state.get_i64(&["mission", "missionGroups", group]) == Some(1) {
        return Ok(0);
    }
    let def = some_or!(load_group(pkg, group), return Ok(0));
    if !group_unlocked(state, &def) {
        return Ok(0);
    }
    let index = mission_index(pkg);
    let Some(SubGroup { ids, .. }) = index.groups.get(group) else {
        return Ok(0);
    };
    let mut created = 0;
    for mission_id in ids {
        if state.contains(&["mission", "missions", "SUB", mission_id.as_str()]) {
            continue;
        }
        let meta = some_or!(index.definitions.get(mission_id), continue);
        // 同组可有多条并行链，如 sub_7 与 sub_8 同时开放，不能根据数字后缀串联。
        created += seed_mission(state, pkg, meta)?;
    }
    ensure_group_marker(state, group)?;
    Ok(created)
}

fn seed_following_guide_groups(
    state: &mut PlayerState,
    pkg: &Package,
    completed_group: &str,
) -> RuleResult<usize> {
    let mut touched = 0;
    let index = group_refresh_index(pkg);
    let Some(groups) = index.guide_following.get(completed_group) else { return Ok(0) };
    let missions = mission_index(pkg);
    for (id, group) in groups {
        if !group_unlocked(state, group)
            || state.get_i64(&["mission", "missionGroups", id]) == Some(1)
        {
            continue;
        }
        for mission_id in &group.mission_ids {
            let Some(meta) = missions.definitions.get(mission_id) else { continue };
            if !state.contains(&state_path(&meta.ty, mission_id)) {
                touched += seed_mission(state, pkg, meta)?;
            }
        }
        ensure_group_marker(state, id)?;
    }
    Ok(touched)
}

pub fn sync_sub_missions(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
    let mut touched = 0;
    let existing: HashSet<_> = state
        .object_keys(&["mission", "missions", "SUB"])
        .unwrap_or_default()
        .into_iter()
        .collect();
    if existing.is_empty() {
        touched += ensure_group(state, pkg, NEWBIE_SUB_GROUP)?;
    }
    let index = mission_index(pkg);
    for (group, SubGroup { ids, gated_head }) in &index.groups {
        if existing.is_empty() && group == NEWBIE_SUB_GROUP {
            continue;
        }
        if ids.iter().any(|id| existing.contains(id)) {
            if ids.iter().any(|id| !existing.contains(id))
                || state.get_i64(&["mission", "missionGroups", group]).is_none()
            {
                touched += ensure_group(state, pkg, group)?;
            }
            continue;
        }
        if gated_head.as_ref().is_some_and(|head| conditions_met(state, pkg, head)) {
            touched += ensure_group(state, pkg, group)?;
        }
    }
    Ok(touched)
}

// 官服仅保留当期奖励档位，换期时须替换整表。
fn reset_rewards_ladder(
    state: &mut PlayerState,
    pkg: &Package,
    is_weekly: bool,
    now: i64,
) -> RuleResult<bool> {
    let period = RewardPeriod::current(pkg, now, is_weekly);
    let mut changed = false;
    if state.get_i64_or_zero(&period.balance()) != 0 {
        state.set_i64(&period.balance(), 0)?;
        changed = true;
    }
    // 数据缺当期奖励组：不清档位表，避免把已领标记整表抹掉。
    if period.group.is_empty() {
        return Ok(changed);
    }
    let tiers = period_rewards_for_group(pkg, is_weekly, &period.group, now);
    if tiers.is_empty() {
        return Ok(changed);
    }
    let mut ladder = Map::new();
    for (_, def) in tiers {
        ladder.insert(def.id, json!(0));
    }
    let node = Value::Object(ladder);
    let path = ["mission", "missionRewards", "rewards", period.bucket];
    if state.get(&path).as_ref() != Some(&node) {
        state.set_value(&path, node)?;
        changed = true;
    }
    Ok(changed)
}

fn seed_node(meta: &MissionDef) -> Value {
    let state = if meta.pre_mission_ids.is_empty() {
        MISSION_STATE_ACTIVE
    } else {
        MISSION_STATE_LOCKED
    };
    mission_node(state, target_of(meta), 0)
}

fn reseed_group_bucket<'a>(
    state: &mut PlayerState,
    pkg: &Package,
    bucket: &str,
    mission_ids: impl IntoIterator<Item = &'a str>,
) -> RuleResult<usize> {
    let index = mission_index(pkg);
    let mut rebuilt = Map::new();
    let mut groups = std::collections::BTreeSet::new();
    for id in mission_ids {
        let meta = some_or!(index.definition(id), continue);
        if !meta.mission_group.is_empty() {
            groups.insert(meta.mission_group.clone());
        }
        rebuilt.insert(id.to_owned(), seed_node(&meta));
    }
    let rebuilt = Value::Object(rebuilt);
    let mut changed = state.set_value(&["mission", "missions", bucket], rebuilt)?;
    // 周期任务组可以再次完成，不能保留上个周期的组完成标记。
    for group in groups {
        changed |= state.set_i64(&["mission", "missionGroups", &group], 0)?;
    }
    Ok(usize::from(changed))
}

fn reseed_daily(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let group = daily_mission_group(pkg, now);
    if group.is_empty() {
        // 数据缺当期周期：不动存档，避免把日常任务整桶清空。
        return Ok(0);
    }
    let Some(def) = load_group(pkg, &group) else { return Ok(0) };
    reseed_group_bucket(state, pkg, "DAILY", def.mission_ids.iter().map(String::as_str))
}

// 普通周任务组与周奖励档位使用各自的时间窗，不能从奖励组编号推算任务组。
fn weekly_open(pkg: &Package, meta: &MissionDef, now: i64) -> bool {
    meta.mission_group.is_empty()
        || group_refresh_index(pkg).weekly.get(&meta.mission_group).is_some_and(|group| group.is_open(now))
}

fn reseed_weekly(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let index = mission_index(pkg);
    if index.weekly.is_empty() {
        return Ok(0);
    }
    let ids = index.weekly.iter().filter(|meta| weekly_open(pkg, meta, now)).map(|meta| meta.id.as_str());
    reseed_group_bucket(state, pkg, WEEKLY_MISSION_TYPE, ids)
}

// 周中换组不重置同周点数、奖励档位或仍开放的任务，亦不推进共享的换日锚。
fn weekly_changes(state: &mut PlayerState, pkg: &Package, now: i64) -> Vec<(Arc<MissionDef>, bool)> {
    let last = dtnext_rules_core::mission::last_refresh_ts(state);
    if now <= last {
        return Vec::new();
    }
    let groups = group_refresh_index(pkg);
    let crossed = |group: &GroupDef| {
        (last < group.start_ts && group.start_ts <= now)
            || (last <= group.end_ts && group.end_ts < now)
    };
    let mut affected = groups.weekly.iter().filter(|(_, group)| crossed(group)).peekable();
    if affected.peek().is_none() {
        return Vec::new();
    }
    let index = mission_index(pkg);
    let mut changes = Vec::new();
    for (group_id, group) in affected {
        let open = group.is_open(now);
        for meta in index.weekly_in_group(group_id) {
            if state.contains(&state_path(&meta.ty, &meta.id)) != open {
                changes.push((Arc::clone(meta), open));
            }
        }
    }
    changes.sort_unstable_by(|a, b| a.0.id.cmp(&b.0.id));
    changes
}

pub fn mission_period_due(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    dtnext_rules_core::mission::mission_period_due(state, now)
        || dtnext_rules_core::item::practice::refill_due(state, pkg, now)
        || !weekly_changes(state, pkg, now).is_empty()
}

fn update_weekly_windows(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let mut touched = 0;
    for (meta, open) in weekly_changes(state, pkg, now) {
        let path = state_path(WEEKLY_MISSION_TYPE, &meta.id);
        if open {
            touched += usize::from(state.set_value(&path, seed_node(&meta))?);
            state.set_i64(&["mission", "missionGroups", &meta.mission_group], 0)?;
        } else {
            touched += usize::from(state.remove_value_with_delta(&path)?);
        }
    }
    Ok(touched)
}

// 业务操作前只刷新周期，不能改变在线时间或战斗会话密钥。
pub fn refresh_mission_period(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let mut touched = dtnext_rules_core::item::practice::refresh(state, pkg, now)?;
    let Some(reset) = begin_period_reset(state, now)? else {
        return Ok(touched + update_weekly_windows(state, pkg, now)?);
    };
    touched += reset.changed;
    // 旧包只证实有限次；换日后已存的昨日余次失效，不能补一个未知额度。
    if dtnext_rules_core::item::buy_ap_unlimited(pkg) == Some(false)
        && state.get_i64_or_zero(&["status", "buyApRemainTimes"]) > 0
    {
        touched += usize::from(state.set_i64(&["status", "buyApRemainTimes"], 0)?);
    }
    touched += reseed_daily(state, pkg, now)?;
    if reset_rewards_ladder(state, pkg, false, now)? {
        touched += 1;
    }
    if reset.weekly {
        let owned_so = owned_special_operators(state, pkg);
        touched += reseed_weekly(state, pkg, now)?;
        touched += seed_special_operator_weekly(state, pkg, now, true, &owned_so)?;
        if reset_rewards_ladder(state, pkg, true, now)? {
            touched += 1;
        }
    } else {
        touched += update_weekly_windows(state, pkg, now)?;
    }
    state.set_i64(&LAST_REFRESH_PATH, now)?;
    Ok(touched + 1)
}

// 官服 lastRefreshTs 可早于 lastOnlineTs 和 pushFlags.status，后两者只在新会话更新。
fn reset_periodic(
    state: &mut PlayerState, pkg: &Package, now: i64, owned_so: &HashSet<String>,
) -> RuleResult<usize> {
    let mut touched = refresh_mission_period(state, pkg, now)?;
    touched += seed_special_operator_weekly(state, pkg, now, false, owned_so)?;
    touched += seed_special_operator(state, pkg, owned_so)?;
    let last_online = state.get_i64_or_zero(&LAST_ONLINE_PATH);
    if last_online <= 0 || now.saturating_sub(last_online) >= SESSION_GAP_SECONDS {
        state.set_i64(&LAST_ONLINE_PATH, now)?;
        state.set_i64(&PUSH_FLAGS_STATUS_PATH, now)?;
        touched += 1;
    }
    Ok(touched)
}

fn repair_progress(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
    let buckets = some_or!(state.object_keys(&["mission", "missions"]), return Ok(0));
    let mut touched = 0;
    let index = mission_index(pkg);
    for bucket in buckets {
        for (mission_id, meta) in index.candidates(state, &bucket, None) {
            if bucket != meta.ty || mission_id.as_ref() != meta.id {
                continue;
            }
            let phase = state_of(state, &bucket, &mission_id);
            if !matches!(phase, MISSION_STATE_LOCKED | MISSION_STATE_ACTIVE | MISSION_STATE_CLAIMED) {
                continue;
            }
            let raw = state.get(&["mission", "missions", &bucket, &mission_id, "progress"]);
            let entries = raw.as_ref().and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            // 只合并完全相同的重复条目，不把不同子目标压成第一项。
            if entries.windows(2).any(|pair| pair[0] != pair[1]) {
                continue;
            }
            let first = entries.first();
            let target = first.and_then(|row| row.get("target")?.as_i64()).filter(|&n| n > 0);
            let value = first.and_then(|row| row.get("value")?.as_i64()).filter(|&n| n >= 0);
            if entries.len() == 1 && target.is_some() && value.is_some() {
                continue;
            }
            let target = target.unwrap_or_else(|| target_of(&meta).max(1));
            let minimum = if phase == MISSION_STATE_CLAIMED {
                MissionTarget::new(&meta, target).required()
            } else {
                0
            };
            touched += usize::from(write_node(state, &meta, phase, target, value.unwrap_or(0).max(minimum))?);
        }
    }
    Ok(touched)
}

pub(crate) struct CheckedMissions {
    index: Weak<MissionIndex>,
    missions: ObjectStamp,
    groups: ObjectStamp,
    stages: ObjectStamp,
    active: Vec<Arc<MissionDef>>,
}

impl CheckedMissions {
    fn capture(state: &mut PlayerState, index: &Arc<MissionIndex>) -> Option<Self> {
        if state.object_len(&["mission", "missions", "MAIN"])? == 0 {
            return None;
        }
        Some(Self {
            index: Arc::downgrade(index),
            missions: state.object_stamp(&["mission", "missions"])?,
            groups: state.object_stamp(&["mission", "missionGroups"])?,
            stages: state.object_stamp(&["dungeon", "stages"])?,
            active: Vec::new(),
        })
    }

    fn matches(&self, state: &mut PlayerState, index: &Arc<MissionIndex>) -> bool {
        self.index.as_ptr() == Arc::as_ptr(index)
            && state.object_stamp(&["mission", "missions"]).is_some_and(|s| self.missions.matches(&s))
            && state.object_stamp(&["mission", "missionGroups"]).is_some_and(|s| self.groups.matches(&s))
            && state.object_stamp(&["dungeon", "stages"]).is_some_and(|s| self.stages.matches(&s))
    }
}

fn refresh_active(
    state: &mut PlayerState,
    pkg: &Package,
    index: &MissionIndex,
    mut checked: Option<&mut CheckedMissions>,
    rules: &MissionRules,
) -> RuleResult<usize> {
    let buckets = some_or!(state.object_keys(&["mission", "missions"]), return Ok(0));
    let mut touched = 0;
    for bucket in buckets {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if (rules.external_progress)(pkg, &meta)
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
            if let Some(check) = checked.as_deref_mut() {
                check.active.push(meta);
            }
        }
    }
    Ok(touched)
}

// 只为无历史的新号补唯一且生效的 MAIN 根组，多根时无法推断入口。
fn seed_initial_main(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    if state.object_len(&["mission", "missions", "MAIN"]).unwrap_or(0) > 0 {
        return Ok(0);
    }
    let index = group_refresh_index(pkg);
    let [(id, group)] = index.main_roots.as_slice() else {
        return Ok(0);
    };
    if index.main_ids.iter().any(|id| state.get_i64(&["mission", "missionGroups", id]) == Some(1)) {
        return Ok(0);
    }
    if !group.is_open(now) || group.mission_ids.is_empty() {
        return Ok(0);
    }
    let missions_by_id = mission_index(pkg);
    let mut missions = Vec::with_capacity(group.mission_ids.len());
    for mission_id in &group.mission_ids {
        let Some(meta) = missions_by_id.definitions.get(mission_id) else { return Ok(0) };
        if meta.ty != "MAIN" || meta.mission_group != *id {
            return Ok(0);
        }
        missions.push(meta);
    }
    let mut touched = 0;
    for meta in missions {
        touched += seed_mission(state, pkg, meta)?;
    }
    ensure_group_marker(state, id)?;
    Ok(touched)
}

pub(crate) fn refresh_progress(
    state: &mut PlayerState, pkg: &Package, now: i64, owned: &HashSet<String>,
    checked: &mut Option<Arc<CheckedMissions>>,
    rules: &MissionRules,
) -> RuleResult<usize> {
    let mut touched = reset_periodic(state, pkg, now, owned)?;
    let index = mission_index(pkg);
    if let Some(last) = checked.as_ref().filter(|last| last.matches(state, &index)) {
        // 仅复用任务选择和顺序。进度还会读取干员、基建、等级等实时状态。
        for meta in &last.active {
            touched += usize::from(refresh_mission(state, pkg, meta)?);
        }
    } else {
        let before = touched;
        let mut next = CheckedMissions::capture(state, &index);
        touched += repair_progress(state, pkg)?;
        touched += repair_completed_groups(state, pkg)?;
        touched += seed_initial_main(state, pkg, now)?;
        touched += sync_sub_missions(state, pkg)?;
        touched += unlock_ready_missions(state, pkg, rules)?;
        // 补组标记可能写入但不增加 touched，必须同时核对对象标记。
        next = next.filter(|check| touched == before && check.matches(state, &index));
        touched += refresh_active(state, pkg, &index, next.as_mut(), rules)?;
        *checked = next.filter(|check| check.matches(state, &index)).map(Arc::new);
    }
    Ok(touched)
}

// MAIN 没有显式前置时按编号推进，其他分组须按任务图解锁。
fn next_main_mission(state: &mut PlayerState, pkg: &Package, id: &str) -> Option<Arc<MissionDef>> {
    let (prefix, tail) = id.rsplit_once('_')?;
    let number = tail.parse::<i64>().ok()?.checked_add(1)?;
    let next = mission_index(pkg).definition(&format!("{prefix}_{number}"))?;
    (next.ty == "MAIN"
        && matches!(state_of(state, &next.ty, &next.id), 0 | MISSION_STATE_LOCKED)
        && conditions_met(state, pkg, &next))
        .then_some(next)
}

fn unlock_ready_missions(
    state: &mut PlayerState,
    pkg: &Package,
    rules: &MissionRules,
) -> RuleResult<usize> {
    let mut touched = 0;
    let buckets = some_or!(state.object_keys(&["mission", "missions"]), return Ok(0));
    let index = mission_index(pkg);
    for bucket in buckets {
        for (id, meta) in index.unlock_candidates(state, &bucket) {
            // 旧日常别名可能已在本轮激活同一规范键。
            if bucket == "DAILY" && state_of(state, &bucket, &id) != MISSION_STATE_LOCKED {
                continue;
            }
            if (rules.external_progress)(pkg, &meta) || !conditions_met(state, pkg, &meta) {
                continue;
            }
            let (target, value) = first_progress(state, &meta)
                .unwrap_or_else(|| (target_of(&meta), 0));
            let value = periodic_predecessor(&meta, &index.definitions)
                .map_or(value, |prior| value.max(saved_value(state, prior)));
            if write_node(state, &meta, MISSION_STATE_ACTIVE, target.max(1), value)? {
                touched += 1;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
        }
    }
    Ok(touched)
}
