// BreakFeeAdd 提高周上限，不计入当周合成玉收益。训练场景不产出合成玉。
mod period;
mod sweep;

pub use period::{
    campaign_budget, ex_mission_reward, needs_status_refresh, refresh,
    settle_earned_ex_missions, CampaignBudget,
};
pub(crate) use period::total_fee;
pub use sweep::{battle_sweep, SweepOutcome};
pub(crate) use sweep::sweep_preview;

use period::CampaignPeriod;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::backflow::campaign::{campaign_root, CAMPAIGN_TABLE};
use dtnext_rules_core::item::{GOLD_ID, GOLD_TYPE};
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use crate::battle::{CAMPAIGN_DIAMOND_ID, CAMPAIGN_DIAMOND_TYPE};
use crate::grant::grant_rewards;

const CAMPAIGNS_CONTAINER: &str = "Campaigns";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum CampaignStageKind {
    Permanent = 1,
    Rotate = 2,
    Training = 3,
}

impl CampaignStageKind {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(value: i64) -> Option<Self> {
        match value {
            1 => Some(Self::Permanent),
            2 => Some(Self::Rotate),
            3 => Some(Self::Training),
            _ => None,
        }
    }
}

/// 已达到的最高收益档；kill_cnt 是阶梯门槛，并非传入的原始歼灭数。
#[derive(Debug, Clone, Copy, Default)]
pub struct CampaignGain {
    pub kill_cnt: i64,
    pub ap_return: i64,
    pub favor: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub diamond_shd: i64,
    battle_record: Option<(&'static str, i64)>,
}

// 内容包只列作战记录类型。切城的中间档位缺少可靠结算数量。
fn battle_record(id: Option<&str>, kills: i64) -> Option<(&'static str, i64)> {
    match (id?, kills) {
        ("2001", 100) => Some(("2001", 5)),
        ("2001", 400) => Some(("2001", 15)),
        ("2002", 100 | 200 | 250 | 300) => Some(("2002", kills / 50)),
        ("2002", 325 | 350 | 375 | 400) => Some(("2002", 6 + (kills - 300) / 25)),
        _ => None,
    }
}

impl CampaignGain {
    pub(crate) fn grant(self, state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Vec<RewardBundle>> {
        let mut rewards = vec![RewardBundle::new(GOLD_ID, self.gold_gain, GOLD_TYPE)];
        if self.kill_cnt == 0 {
            return Ok(rewards);
        }
        if let Some((id, count)) = self.battle_record {
            rewards.push(RewardBundle::new(id, count, "CARD_EXP"));
        }
        grant_rewards(state, Some(package), now, &rewards)
    }
}

fn campaign<'a>(package: &'a Package, stage_id: &str) -> RuleResult<Record<'a>> {
    package
        .record(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER, stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知剿灭委托：{stage_id}")))
}

fn gain_ladders(
    package: &Package,
    stage_id: &str,
    kind: CampaignStageKind,
) -> RuleResult<Vec<CampaignGain>> {
    let data = campaign(package, stage_id)?;
    let gains = data.list("DropGains").or_internal("剿灭收益配置缺失")?;
    let entry = gains.find_by_i64("Key", kind.as_i64())
        .or_bad_request("该关卡不支持此剿灭阶段类型")?;
    let drops = entry.table("Value").or_internal("剿灭收益配置缺失")?;
    let list = drops.list("GainLadders").or_internal("剿灭收益档位表缺失")?;
    let record = drops.records("DisplayDetailRewards")
        .find(|row| row.enum_name("Type", ITEM_TYPE_ENUM) == Some("CARD_EXP"))
        .and_then(|row| row.nonempty_str("Id"));
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("剿灭收益档位无效")?;
        let kill_cnt = entry.require_i64("KillCnt")?.max(0);
        out.push(CampaignGain {
            kill_cnt,
            battle_record: battle_record(record, kill_cnt),
            ap_return: entry.require_i64("ApFailReturn")?.max(0),
            favor: entry.require_i64("Favor")?.max(0),
            exp_gain: entry.require_i64("ExpGain")?.max(0),
            gold_gain: entry.require_i64("GoldGain")?.max(0),
            diamond_shd: entry.require_i64("DisplayDiamondShdNum")?.max(0),
        });
    }
    out.sort_by_key(|entry| entry.kill_cnt);
    Ok(out)
}

pub fn campaign_gain(
    package: &Package,
    stage_id: &str,
    kind: CampaignStageKind,
    kills: i64,
) -> RuleResult<CampaignGain> {
    let list = gain_ladders(package, stage_id, kind)?;
    // 客户端 GetGainDataOrDefault 在未达到任何档位时返回零收益。
    Ok(list
        .into_iter()
        .rev()
        .find(|gain| gain.kill_cnt <= kills.max(0))
        .unwrap_or_default())
}

#[derive(Clone, Copy)]
struct CampaignGoal {
    kills: i64,
    rewards: usize,
}

impl CampaignGoal {
    fn load(data: Record<'_>) -> RuleResult<Self> {
        let breaks = data.list("BreakLadders").or_internal("剿灭突破档位缺失")?;
        let gains = data.list("DropGains").or_internal("剿灭收益配置缺失")?;
        let mut kills = highest_kills(breaks)?;
        for index in 0..gains.len() {
            let rows = gains.table(index).and_then(|row| row.table("Value"))
                .and_then(|value| value.table_list_or_empty("GainLadders")).or_internal("剿灭收益档位表缺失")?;
            kills = kills.max(highest_kills(rows)?);
        }
        RuleError::reject_if(kills <= 0, "剿灭歼灭数上限配置缺失")?;
        Ok(Self { kills, rewards: breaks.len() })
    }
}

fn highest_kills(rows: dtnext_data::List<'_>) -> RuleResult<i64> {
    let mut kills = 0;
    for index in 0..rows.len() {
        let row = rows.table(index).or_internal("剿灭档位无效")?;
        kills = kills.max(row.require_i64("KillCnt")?);
    }
    Ok(kills)
}

fn campaign_goal(package: &Package, id: &str) -> RuleResult<CampaignGoal> {
    struct Goals(std::collections::HashMap<String, RuleResult<CampaignGoal>>);
    let goals = package.cached_projection(|| Goals(
        package.records(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER)
            .map(|(id, row)| (id.to_owned(), CampaignGoal::load(row))).collect(),
    ));
    goals.0.get(id).cloned().or_bad_request("未知剿灭委托")?
}

pub fn campaign_max_kills(package: &Package, stage_id: &str) -> RuleResult<i64> {
    Ok(campaign_goal(package, stage_id)?.kills)
}

const CAMPAIGN: &str = "campaignsV2";

fn write(state: &mut PlayerState, path: &[&str], value: Value) -> RuleResult<bool> {
    Ok(state.set_value_with_delta_root(&[CAMPAIGN], path, value)?)
}

fn check_campaign_unlock(
    state: &mut PlayerState,
    package: &Package,
    kind: CampaignStageKind,
    stage_id: &str,
) -> RuleResult {
    let constants = campaign_root(package)
        .and_then(|root| root.table("CampaignConstTable")).or_bad_request("剿灭解锁配置缺失")?;
    let fields: &[&str] = if kind == CampaignStageKind::Permanent {
        &["SystemPreposedStage"]
    } else {
        &["SystemPreposedStage", "RotatePreposedStage"]
    };
    for field in fields {
        let required_stage = constants.str(field).unwrap_or("");
        RuleError::reject_if(required_stage.is_empty() || !stage_cleared(state, required_stage), "剿灭前置主线尚未通关")?;
    }
    // 客户端以 dungeon.stages 的存在表示已解锁；服务端按真实条件判断，旧档缺键由刷新补齐。
    let stage = crate::battle::resolve_stage(package, stage_id).or_bad_request("剿灭关卡配置缺失")?;
    if !crate::battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Err(RuleError::bad_request("剿灭关卡前置条件尚未完成"));
    }
    Ok(())
}

pub fn validate_campaign_stage(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> RuleResult<CampaignStageKind> {
    let period = CampaignPeriod::load(state, package, now)?;
    let kind = period.stage(stage_id)?.kind;
    check_campaign_unlock(state, package, kind, stage_id)?;
    Ok(kind)
}

pub(super) fn sweep_start_time(package: &Package) -> Option<i64> {
    campaign_root(package)?.table("CampaignConstTable")?.i64("SweepStartTime")
}

fn stage_instance(state: &mut PlayerState, stage_id: &str, count: usize) -> RuleResult<Value> {
    let mut instance = state.get(&[CAMPAIGN, "instances", stage_id])
        .unwrap_or_else(|| json!({"maxKills": 0, "rewardStatus": []}));
    let status = instance.get_mut("rewardStatus").and_then(Value::as_array_mut)
        .or_internal("剿灭突破奖励领取记录无效")?;
    status.resize(status.len().max(count), json!(0));
    Ok(instance)
}

fn all_claimed(status: &[Value], count: usize) -> bool {
    count > 0 && status.get(..count).is_some_and(|slots| {
        slots.iter().all(|value| value.as_i64() == Some(1))
    })
}

pub(crate) fn fully_rewarded(package: &Package, stage_id: &str, instance: &Value) -> bool {
    let Ok(goal) = campaign_goal(package, stage_id) else { return false };
    instance["maxKills"].i64_or_zero() >= goal.kills
        && instance.field_array("rewardStatus").is_some_and(|slots| all_claimed(slots, goal.rewards))
}

pub(crate) struct CampaignPayout {
    pub before: i64,
    pub gained: i64,
    pub rewards: Vec<RewardBundle>,
}

impl CampaignPeriod<'_> {
    fn credit(mut self, state: &mut PlayerState, amount: i64) -> RuleResult<CampaignPayout> {
        let (package, now) = (self.package, self.now);
        let before = self.budget.current;
        let gained = self.budget.earn(amount);
        self.commit(state)?;
        crate::backflow::advance(state, package, now, crate::backflow::Progress::Annihilation, gained)?;
        let rewards = if gained > 0 {
            grant_rewards(state, Some(package), now, &[
                RewardBundle::new(CAMPAIGN_DIAMOND_ID, gained, CAMPAIGN_DIAMOND_TYPE),
            ])?
        } else {
            Vec::new()
        };
        Ok(CampaignPayout { before, gained, rewards })
    }
}

// 以开战时的委托类型结算，避免跨轮换重分类。
pub(crate) fn accrue_campaign_result(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    (kind, gain): (CampaignStageKind, CampaignGain),
    kills: i64,
    eligible_for_sweep: bool,
) -> RuleResult<CampaignPayout> {
    let goal = campaign_goal(package, stage_id)?;
    let mut period = CampaignPeriod::load(state, package, now)?;
    let mut instance = stage_instance(state, stage_id, goal.rewards)?;
    let recorded = instance["maxKills"].i64_or_zero();
    if kills > recorded {
        instance["maxKills"] = json!(kills);
    }
    if kind == CampaignStageKind::Rotate {
        period.advance_missions(state, stage_id, recorded.max(kills))?;
    }
    let payout = period.credit(state, gain.diamond_shd)?;
    write(state, &["instances", stage_id], instance)?;
    if eligible_for_sweep
        && state.get_i64(&[CAMPAIGN, "sweepMaxKills", stage_id]).is_none_or(|best| kills > best)
    {
        write(state, &["sweepMaxKills", stage_id], json!(kills))?;
    }
    Ok(payout)
}

pub fn break_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    index_list: &[i64],
) -> RuleResult<BreakRewardOutcome> {
    let ladders = ladders(package, stage_id)?;
    let mut period = CampaignPeriod::load(state, package, now)?;
    let mut instance = stage_instance(state, stage_id, ladders.len())?;
    let max_kills = instance["maxKills"].i64_or_zero().max(0);
    let status = instance["rewardStatus"].as_array_mut().expect("stage_instance");
    let wanted: Vec<usize> = if index_list.is_empty() {
        (0..ladders.len()).collect()
    } else {
        index_list
            .iter()
            .filter_map(|index| usize::try_from(*index).ok())
            .filter(|index| *index < ladders.len())
            .collect()
    };
    let mut rewards = Vec::new();
    let mut fee = 0i64;
    let mut newly_claimed = false;
    for index in wanted {
        if status[index].i64_or_zero() != 0 || max_kills < ladders[index].kill_cnt {
            continue;
        }
        status[index] = json!(1);
        fee = fee.saturating_add(ladders[index].fee_add.max(0));
        rewards.extend(ladders[index].rewards.iter().cloned());
        newly_claimed = true;
    }
    let all_claimed = all_claimed(status, ladders.len());
    let fee_add = period.budget.raise_limit(fee);
    period.commit(state)?;
    write(state, &["instances", stage_id], instance)?;
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    if newly_claimed && all_claimed {
        dtnext_rules_core::mission::on_complete_break_reward(state, package)?;
    }
    Ok(BreakRewardOutcome {
        fee_add,
        items,
        all_claimed,
    })
}

struct Ladder {
    kill_cnt: i64,
    fee_add: i64,
    rewards: Vec<RewardBundle>,
}

fn ladders(package: &Package, stage_id: &str) -> RuleResult<Vec<Ladder>> {
    let record = campaign(package, stage_id)?;
    let list = record.list("BreakLadders").or_internal("剿灭突破档位缺失")?;
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("剿灭突破档位无效")?;
        let rewards = entry.list("Rewards").or_internal("剿灭突破奖励缺失")?;
        out.push(Ladder {
            kill_cnt: entry.require_i64("KillCnt")?,
            fee_add: entry.require_i64("BreakFeeAdd")?,
            rewards: RewardBundle::from_list(package, rewards)?,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Default)]
pub struct BreakRewardOutcome {
    pub fee_add: i64,
    pub items: Vec<RewardBundle>,
    pub all_claimed: bool,
}
