use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dtnext_rules_core::backflow::campaign::{active_period, in_period};
use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::str_list;
use dtnext_state::{DungeonStageEntry, DungeonStageField};

const MISSIONS_CONTAINER: &str = "CampaignMissions";
const RETURN_OPEN: &[&str] = &["backflow", "currentV2", "campaignFullOpen"];
const RETURN_WINDOW: &[&str] = &["campaign", "returnTraining"];
const DAY_SECONDS: i64 = 86_400;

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
        let last = state.get_i64_or_zero(&[CAMPAIGN, "lastRefreshTs"]);
        if last <= 0 || crate::reset::game_week_key(last) != crate::reset::game_week_key(now) {
            return Some(Self { current: 0, total, refreshed_at: now });
        }
        let current = state.get_i64_or_zero(&[CAMPAIGN, "campaignCurrentFee"]).max(0);
        Some(Self { current, total, refreshed_at: last })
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

#[derive(Clone, Copy)]
struct ReturnTrainingWindow {
    start: i64,
    end: i64,
}

/// 原生今天开关和剩余天数来自可信玩家存档。没有回归权益时，不凭离线时间推导。
fn return_training_window(state: &mut PlayerState, package: &Package, now: i64) -> Option<ReturnTrainingWindow> {
    if let Some(open) = crate::backflow::campaign_open(state, package, now) {
        return open.then(|| ReturnTrainingWindow { start: now, end: crate::next_daily_boundary(now) });
    }
    if state.get(&["backflow", "open"]).and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let current = state.object_row(&["backflow", "currentV2"])?;
    let start = current.get_i64("start").filter(|ts| *ts > 0 && *ts <= now)?;
    let finish = current.get_i64("finishTs").filter(|ts| *ts > start)?;
    let open = current.member("campaignFullOpen")?;
    if open.get_value("today")?.as_bool() != Some(true) {
        return None;
    }
    let days = i32::try_from(open.get_i64("remain")?).ok()?;
    if days <= 0 {
        return None;
    }

    let end = if let Some(frozen) = crate::ext::ext_get(state, RETURN_WINDOW)
        .filter(|anchor| anchor["start"].as_i64() == Some(start))
    {
        frozen["end"].as_i64()?.min(finish)
    } else {
        // 首次读取导入权益时，按存档的登录游戏日计算，不从导入当天重新计满。
        let observed = state
            .get_i64(&["status", "lastOnlineTs"])
            .filter(|ts| *ts >= start && *ts <= now)
            .unwrap_or(start);
        crate::reset::latest_game_day_start(observed)
            .saturating_add(i64::from(days) * DAY_SECONDS)
            .min(finish)
    };
    Some(ReturnTrainingWindow { start, end })
}

fn refresh_return_training(
    state: &mut PlayerState,
    now: i64,
    window: Option<ReturnTrainingWindow>,
) -> RuleResult<bool> {
    let window = some_or!(window.filter(|_| !crate::backflow::owns_period(state)), return Ok(false));
    let mut changed = crate::ext::ext_set(
        state,
        RETURN_WINDOW,
        json!({"start": window.start, "end": window.end}),
    )?;
    let game_day = crate::reset::latest_game_day_start(now);
    let seconds = window.end.saturating_sub(game_day).max(0);
    let remain = seconds.saturating_add(DAY_SECONDS - 1) / DAY_SECONDS;
    let active = now < window.end;
    let mut native = state.get(RETURN_OPEN).unwrap_or(Value::Null);
    if let Some(fields) = native.as_object_mut() {
        fields.insert("today".into(), json!(active));
        fields.insert("remain".into(), json!(if active { remain } else { 0 }));
        changed |= state.set_value(RETURN_OPEN, native)?;
    }
    Ok(changed)
}

/// 只有存在回流权益的账号才在高频状态同步中检查此窗口；到期那次也要下发关闭。
pub fn needs_return_training_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    return_training_window(state, package, now).is_some()
}

struct CampaignSchedule<'a> {
    permanent: Vec<String>,
    rotate: &'a str,
    training: BTreeSet<String>,
    active_group: &'a str,
    rotation_group: &'a str,
    training_group: &'a str,
    all_open_group: &'a str,
}

impl<'a> CampaignSchedule<'a> {
    fn at(package: &'a Package, now: i64, return_window: Option<ReturnTrainingWindow>) -> RuleResult<Self> {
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
        if all_open.is_some() || return_window.is_some_and(|window| now < window.end) {
            // 公共／回流全开只包含已结束轮换的委托，当前委托和未来关卡保持原规则。
            if let Some(list) = data.list("CampaignRotateStageOpenTimes") {
                for entry in list.records() {
                    let end = entry.require_i64("EndTs")?;
                    if end > 0 && end < now {
                        if let Some(stage_id) = entry.str("StageId") {
                            training_stages.insert(stage_id.to_string());
                        }
                    }
                }
            }
        }
        training_stages.retain(|id| id != rotate_stage && !permanent_stages.contains(id));
        let group = |period: Option<Record<'a>>| period.and_then(|row| row.str("GroupId")).unwrap_or("");
        Ok(Self {
            permanent: permanent_stages,
            rotate: rotate_stage,
            training: training_stages,
            active_group: group(permanent),
            rotation_group: group(rotate),
            training_group: group(training),
            all_open_group: group(all_open),
        })
    }

    fn store(&self, state: &mut PlayerState) -> RuleResult<bool> {
        let mut changed = write(state, &["activeGroupId"], json!(self.active_group))?;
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
    return_window: Option<ReturnTrainingWindow>,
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
        let return_window = return_training_window(state, package, now);
        Ok(Self {
            package,
            now,
            schedule: CampaignSchedule::at(package, now, return_window)?,
            return_window,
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
            let mut entry = DungeonStageEntry::new(id);
            entry.set(DungeonStageField::NoCostCount, 0);
            changed |= state.put_dungeon_stage_entry(entry)?;
        }
        Ok(changed)
    }

    pub(super) fn commit(self, state: &mut PlayerState) -> RuleResult<bool> {
        let mut changed = self.seed_unlocked(state)?;
        changed |= refresh_return_training(state, self.now, self.return_window)?;
        for key in ["instances", "missions", "sweepMaxKills", "open"] {
            if !state.object_row(&[CAMPAIGN, key]).is_some_and(|row| row.is_object()) {
                changed |= write(state, &[key], json!({}))?;
            }
        }
        changed |= self.budget.store(state)?;
        changed |= self.schedule.store(state)?;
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
