use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dtnext_rules_core::backflow::campaign::{active_period, in_period};
use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::reset::{game_day_key, game_week_key};
use dtnext_rules_core::str_list;

const MISSIONS_CONTAINER: &str = "CampaignMissions";
const LAST_REFRESH: &[&str] = &[CAMPAIGN, "lastRefreshTs"];

fn refresh_due(last: i64, now: i64) -> bool {
    last <= 0 || game_day_key(last) < game_day_key(now)
}

pub(crate) fn total_fee(state: &mut PlayerState, package: &Package) -> Option<i64> {
    state.get_i64(&[CAMPAIGN, "campaignTotalFee"])
        .filter(|value| *value > 0)
        .or_else(|| package.root(GAME_DATA_TABLE)?.i64("InitCampaignTotalFee").filter(|value| *value > 0))
}

#[derive(Debug, Clone, Copy)]
pub struct CampaignBudget {
    pub current: i64,
    pub total: i64,
    refreshed_at: i64,
}

impl CampaignBudget {
    fn read(state: &mut PlayerState, package: &Package, now: i64) -> Option<Self> {
        let total = total_fee(state, package)?;
        let last = state.get_i64_or_zero(LAST_REFRESH);
        // 官服 campaignsV2.lastRefreshTs 跟随账号换日，合成玉收益只在跨周时清零。
        let refreshed_at = if refresh_due(last, now) {
            let daily = dtnext_rules_core::mission::last_refresh_ts(state);
            if daily > 0 && daily <= now && game_day_key(daily) == game_day_key(now) {
                daily
            } else {
                now
            }
        } else {
            last
        };
        let current = if last <= 0 || game_week_key(last) < game_week_key(now) {
            0
        } else {
            state.get_i64_or_zero(&[CAMPAIGN, "campaignCurrentFee"]).max(0)
        };
        Some(Self { current, total, refreshed_at })
    }

    pub fn remaining(&self) -> i64 {
        self.total.saturating_sub(self.current).max(0)
    }

    pub(super) fn raise_limit(&mut self, gain: i64) -> i64 {
        let before = self.total;
        self.total = before.saturating_add(gain.max(0));
        self.total - before
    }

    pub(super) fn earn(&mut self, gain: i64) -> i64 {
        let credited = gain.clamp(0, self.remaining());
        self.current += credited;
        credited
    }

    fn store(self, state: &mut PlayerState) -> RuleResult<bool> {
        let mut changed = write(state, &["campaignTotalFee"], json!(self.total))?;
        changed |= write(state, &["campaignCurrentFee"], json!(self.current))?;
        changed |= write(state, &["lastRefreshTs"], json!(self.refreshed_at))?;
        Ok(changed)
    }
}

pub fn campaign_budget(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<CampaignBudget> {
    CampaignBudget::read(state, package, now).or_bad_request("当前内容包缺少剿灭初始周收益上限")
}

pub fn needs_status_refresh(state: &mut PlayerState, _package: &Package, now: i64) -> bool {
    state.contains(&[CAMPAIGN]) && refresh_due(state.get_i64_or_zero(LAST_REFRESH), now)
}

struct CampaignSchedule<'a> {
    permanent: Vec<String>,
    rotate: &'a str,
    training: BTreeSet<String>,
    published: BTreeSet<String>,
    rotation_group: &'a str,
    training_group: &'a str,
    all_open_group: Option<&'a str>,
}

impl<'a> CampaignSchedule<'a> {
    fn at(package: &'a Package, now: i64, return_open: bool) -> RuleResult<Self> {
        let data = campaign_root(package).or_bad_request("剿灭开放配置缺失")?;
        let permanent = active_period(data, "CampaignGroups", now);
        let rotate = active_period(data, "CampaignRotateStageOpenTimes", now);
        let training = active_period(data, "CampaignTrainingStageOpenTimes", now);
        let all_open = active_period(data, "CampaignTrainingAllOpenTimes", now);
        let permanent_stages = permanent
            .map(|entry| str_list(&entry, "ActiveCamps"))
            .unwrap_or_default();
        let rotate_stage = rotate.and_then(|entry| entry.str("StageId")).unwrap_or("");
        let mut training_stages: BTreeSet<String> = training
            .map(|entry| str_list(&entry, "Stages"))
            .unwrap_or_default()
            .into_iter()
            .collect();
        let mut published: BTreeSet<_> = permanent_stages.iter().cloned().collect();
        for row in data.records("CampaignRotateStageOpenTimes") {
            let start = row.require_i64("StartTs")?;
            if start > now {
                continue;
            }
            let id = row.nonempty_str("StageId").or_internal("剿灭轮换关卡缺失")?;
            published.insert(id.to_owned());
            let end = row.require_i64("EndTs")?;
            if (all_open.is_some() || return_open) && end > 0 && end < now {
                training_stages.insert(id.to_owned());
            }
        }
        training_stages.retain(|id| id != rotate_stage && !permanent_stages.contains(id));
        let group = |period: Option<Record<'a>>| period.and_then(|row| row.str("GroupId")).unwrap_or("");
        Ok(Self {
            permanent: permanent_stages,
            rotate: rotate_stage,
            training: training_stages,
            published,
            rotation_group: group(rotate),
            training_group: group(training),
            all_open_group: all_open.and_then(|row| row.nonempty_str("GroupId")),
        })
    }

    fn store(&self, state: &mut PlayerState, package: &Package) -> RuleResult<bool> {
        let mut changed = state.remove_value_with_delta(&[CAMPAIGN, "activeGroupId"])?;
        // 未解锁或已退出本期训练的委托仍有独立的歼灭、突破奖励记录。
        for id in &self.published {
            let count = campaign_goal(package, id)?.rewards;
            if state.array_len(&[CAMPAIGN, "instances", id, "rewardStatus"]).is_none_or(|n| n < count) {
                let instance = stage_instance(state, id, count)?;
                changed |= write(state, &["instances", id], instance)?;
            }
        }
        for (key, value) in [
            ("permanent", json!(self.permanent)),
            ("rotate", json!(self.rotate)),
            ("rGroup", json!(self.rotation_group)),
            ("training", json!(self.training)),
            ("tGroup", json!(self.training_group)),
            ("tAllOpen", json!(self.all_open_group)),
        ] {
            changed |= write(state, &["open", key], value)?;
        }
        Ok(changed)
    }

    fn stages(&self) -> BTreeMap<&str, CampaignStageKind> {
        let mut stages = BTreeMap::new();
        for id in &self.permanent {
            stages.insert(id.as_str(), CampaignStageKind::Permanent);
        }
        for id in &self.training {
            stages.insert(id.as_str(), CampaignStageKind::Training);
        }
        if !self.rotate.is_empty() {
            stages.insert(self.rotate, CampaignStageKind::Rotate);
        }
        stages
    }
}

struct MissionConfig {
    standard_target: i64,
    small_target: i64,
    fee_add: i64,
}

impl MissionConfig {
    fn read(row: Record<'_>) -> RuleResult<Self> {
        let params = row.list("Param").or_internal("剿灭任务目标缺失")?;
        let target = |index| params.str(index)
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|n| *n > 0)
            .or_internal("剿灭任务目标无效");
        Ok(Self {
            standard_target: target(0)?,
            small_target: target(1)?,
            fee_add: row.require_i64("BreakFeeAdd")?.max(0),
        })
    }

    fn target(&self, small_scale: bool) -> i64 {
        if small_scale { self.small_target } else { self.standard_target }
    }
}

struct MissionTable(BTreeMap<String, MissionConfig>);

fn mission_table(package: &Package) -> RuleResult<Arc<MissionTable>> {
    package.cached_projection(|| {
        let entries = package.record_entries(CAMPAIGN_TABLE, MISSIONS_CONTAINER)
            .or_internal("剿灭任务索引缺失")?;
        let mut table = BTreeMap::new();
        for (id, row) in entries {
            let config = MissionConfig::read(row.or_internal("剿灭任务记录无效")?)?;
            table.insert(id.to_owned(), config);
        }
        Ok(Arc::new(MissionTable(table)))
    }).as_ref().clone()
}

#[derive(Clone, Copy)]
#[repr(i64)]
enum MissionStatus {
    Earned = 1,
    Claimed = 2,
}

pub(super) struct CampaignStage {
    pub(super) kind: CampaignStageKind,
    pub(super) gains: Vec<CampaignGain>,
}

pub(super) struct CampaignPeriod<'a> {
    pub(super) package: &'a Package,
    pub(super) now: i64,
    schedule: CampaignSchedule<'a>,
    pub(super) budget: CampaignBudget,
    mission_changes: BTreeMap<String, MissionStatus>,
}

impl<'a> CampaignPeriod<'a> {
    pub(super) fn load(state: &mut PlayerState, package: &'a Package, now: i64) -> RuleResult<Self> {
        let budget = campaign_budget(state, package, now)?;
        Self::prepare(state, package, now, budget)
    }

    fn prepare(
        state: &mut PlayerState,
        package: &'a Package,
        now: i64,
        budget: CampaignBudget,
    ) -> RuleResult<Self> {
        let return_open = crate::backflow::campaign_open(state, package, now);
        Ok(Self {
            package,
            now,
            schedule: CampaignSchedule::at(package, now, return_open)?,
            budget,
            mission_changes: BTreeMap::new(),
        })
    }

    pub(super) fn stage(&self, stage_id: &str) -> RuleResult<CampaignStage> {
        campaign(self.package, stage_id)?;
        let kind = if self.schedule.permanent.iter().any(|id| id == stage_id) {
            CampaignStageKind::Permanent
        } else if self.schedule.rotate == stage_id && rotation_active(self.package, self.now, stage_id) {
            CampaignStageKind::Rotate
        } else if self.schedule.training.contains(stage_id) {
            CampaignStageKind::Training
        } else {
            return Err(RuleError::bad_request("剿灭关卡当前未开放"));
        };
        let gains = gain_ladders(self.package, stage_id, kind)?;
        Ok(CampaignStage { kind, gains })
    }

    fn refresh_missions(&mut self, state: &mut PlayerState) -> RuleResult {
        let stage_id = self.schedule.rotate;
        if rotation_active(self.package, self.now, stage_id) {
            let kills = state.get_i64_or_zero(&[CAMPAIGN, "instances", stage_id, "maxKills"]);
            self.advance_missions(state, stage_id, kills.max(0))?;
        }
        Ok(())
    }

    pub(super) fn advance_missions(&mut self, state: &mut PlayerState, stage_id: &str, kills: i64) -> RuleResult {
        let row = campaign(self.package, stage_id)?;
        let small = row.require_i64("IsSmallScale")? != 0;
        for (id, config) in &mission_table(self.package)?.0 {
            if kills >= config.target(small)
                && state.get_i64_or_zero(&[CAMPAIGN, "missions", id]) == 0
            {
                self.mission_changes.insert(id.clone(), MissionStatus::Earned);
            }
        }
        Ok(())
    }

    fn claim(&mut self, state: &mut PlayerState, id: &str, config: &MissionConfig) -> Option<i64> {
        let earned = match self.mission_changes.get(id) {
            Some(status) => matches!(status, MissionStatus::Earned),
            None => state.get_i64(&[CAMPAIGN, "missions", id]) == Some(MissionStatus::Earned as i64),
        };
        if !earned {
            return None;
        }
        self.mission_changes.insert(id.to_owned(), MissionStatus::Claimed);
        Some(self.budget.raise_limit(config.fee_add))
    }

    fn seed_unlocked(&self, state: &mut PlayerState) -> RuleResult<bool> {
        let mut changed = false;
        for (id, kind) in self.schedule.stages() {
            if state.contains(&["dungeon", "stages", id])
                || check_campaign_unlock(state, self.package, kind, id).is_err()
                || crate::battle::stage_not_open_yet(self.package, id, self.now)
            {
                continue;
            }
            changed |= state.seed_dungeon_stage(id)?;
        }
        Ok(changed)
    }

    pub(super) fn commit(self, state: &mut PlayerState) -> RuleResult<bool> {
        let mut changed = self.seed_unlocked(state)?;
        for key in ["instances", "missions", "sweepMaxKills", "open"] {
            if !state.contains(&[CAMPAIGN, key]) {
                changed |= write(state, &[key], json!({}))?;
            } else if !state.object_row(&[CAMPAIGN, key]).is_some_and(|row| row.is_object()) {
                return Err(RuleError::internal(format!("剿灭记录 {key} 不是对象")));
            }
        }
        changed |= self.budget.store(state)?;
        changed |= self.schedule.store(state, self.package)?;
        for id in mission_table(self.package)?.0.keys() {
            if let Some(status) = self.mission_changes.get(id) {
                changed |= write(state, &["missions", id], json!(*status as i64))?;
            } else if !state.contains(&[CAMPAIGN, "missions", id]) {
                changed |= write(state, &["missions", id], json!(0))?;
            }
        }
        Ok(changed)
    }
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<bool> {
    if campaign_root(package).is_none() {
        return Ok(false);
    }
    let Some(budget) = CampaignBudget::read(state, package, now) else { return Ok(false) };
    let mut period = CampaignPeriod::prepare(state, package, now, budget)?;
    period.refresh_missions(state)?;
    period.commit(state)
}

fn rotation_active(package: &Package, now: i64, stage_id: &str) -> bool {
    let Some(list) =
        campaign_root(package).and_then(|root| root.list("CampaignRotateStageOpenTimes"))
    else {
        return false;
    };
    list.records()
        .any(|entry| entry.str("StageId") == Some(stage_id) && in_period(entry, now))
}

pub fn ex_mission_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mission_id: &str,
) -> RuleResult<i64> {
    let table = mission_table(package)?;
    let Some(config) = table.0.get(mission_id) else {
        return Ok(0);
    };
    let mut period = CampaignPeriod::load(state, package, now)?;
    period.refresh_missions(state)?;
    let fee = period.claim(state, mission_id, config).unwrap_or(0);
    period.commit(state)?;
    Ok(fee)
}

pub fn settle_earned_ex_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<usize> {
    let table = mission_table(package)?;
    if table.0.is_empty() {
        return Ok(0);
    }
    let mut period = CampaignPeriod::load(state, package, now)?;
    period.refresh_missions(state)?;
    let mut claimed = 0;
    for (id, config) in &table.0 {
        if period.claim(state, id, config).is_some() {
            claimed += 1;
        }
    }
    // 无奖励时不刷新周时间戳和解锁状态。
    if claimed > 0 {
        let mut draft = state.fork();
        period.commit(&mut draft)?;
        *state = draft;
    }
    Ok(claimed)
}
