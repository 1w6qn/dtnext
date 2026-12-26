// BreakFeeAdd 提高周上限，不计入当周合成玉收益。训练场景不产出合成玉。
mod period;
mod sweep;

pub use period::{
    campaign_budget, ex_mission_reward, needs_return_training_refresh, refresh,
    settle_earned_ex_missions, CampaignBudget,
};
pub(crate) use period::total_fee;
pub use sweep::{battle_sweep, SweepOutcome};
pub(crate) use sweep::sweep_preview;

use period::CampaignPeriod;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::backflow::campaign::{campaign_root, CAMPAIGN_TABLE};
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
    let gains = data.list("DropGains").or_bad_request("剿灭收益配置缺失")?;
    for index in 0..gains.len() {
        let entry = some_or!(gains.table(index), continue);
        if entry.i64_or_zero("Key") != kind.as_i64() {
            continue;
        }
        let Some(list) = entry
            .table("Value")
            .and_then(|value| value.list("GainLadders"))
        else {
            break;
        };
        let mut out = Vec::with_capacity(list.len());
        for entry in list.records() {
            out.push(CampaignGain {
                kill_cnt: entry.i64_or_zero("KillCnt").max(0),
                ap_return: entry.i64_or_zero("ApFailReturn").max(0),
                favor: entry.i64_or_zero("Favor").max(0),
                exp_gain: entry.i64_or_zero("ExpGain").max(0),
                gold_gain: entry.i64_or_zero("GoldGain").max(0),
                diamond_shd: entry.i64_or_zero("DisplayDiamondShdNum").max(0),
            });
        }
        out.sort_by_key(|entry| entry.kill_cnt);
        // 客户端 GetGainDataOrDefault 对空收益表返回零收益，不能因此卡住合法战斗结算。
        return Ok(out);
    }
    Err(RuleError::bad_request("该关卡不支持此剿灭阶段类型"))
}

pub fn campaign_gain(
    package: &Package,
    stage_id: &str,
    kind: CampaignStageKind,
    kills: i64,
) -> RuleResult<CampaignGain> {
    let list = gain_ladders(package, stage_id, kind)?;
    Ok(list
        .into_iter()
        .rev()
        .find(|gain| gain.kill_cnt <= kills.max(0))
        .unwrap_or_default())
}

/// 官方表定义的合法歼灭数上界，不信任客户端上报的 maxKills。
pub fn campaign_max_kills(package: &Package, stage_id: &str) -> RuleResult<i64> {
    let data = campaign(package, stage_id)?;
    let mut max_kills = 0;
    if let Some(list) = data.list("BreakLadders") {
        for index in 0..list.len() {
            max_kills = max_kills.max(
                list.table(index)
                    .and_then(|entry| entry.i64("KillCnt"))
                    .unwrap_or(0),
            );
        }
    }
    for kind in [
        CampaignStageKind::Permanent,
        CampaignStageKind::Rotate,
        CampaignStageKind::Training,
    ] {
        if let Ok(gains) = gain_ladders(package, stage_id, kind) {
            max_kills = max_kills.max(gains.iter().map(|gain| gain.kill_cnt).max().unwrap_or(0));
        }
    }
    RuleError::reject_if(max_kills <= 0, "剿灭歼灭数上限配置缺失")?;
    Ok(max_kills)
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

fn stage_instance(state: &mut PlayerState, stage_id: &str) -> Value {
    state.get(&[CAMPAIGN, "instances", stage_id])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"maxKills": 0, "rewardStatus": []}))
}

// kind 须来自开战快照，防止跨轮换重分类。
pub fn accrue_campaign_result(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    kind: CampaignStageKind,
    kills: i64,
    eligible_for_sweep: bool,
) -> RuleResult<i64> {
    let kills = kills.clamp(0, campaign_max_kills(package, stage_id)?);
    let gain = campaign_gain(package, stage_id, kind, kills)?;
    let mut period = CampaignPeriod::load(state, package, now)?;
    let mut instance = stage_instance(state, stage_id);
    let recorded = instance["maxKills"].i64_or_zero();
    if kills > recorded {
        instance["maxKills"] = json!(kills);
    }
    if kind == CampaignStageKind::Rotate {
        period.advance_missions(state, stage_id, recorded.max(kills));
    }
    let fee = period.budget.earn(gain.diamond_shd);
    period.commit(state)?;
    write(state, &["instances", stage_id], instance)?;
    if eligible_for_sweep && kind != CampaignStageKind::Training
        && kills > state.get_i64_or_zero(&[CAMPAIGN, "sweepMaxKills", stage_id])
    {
        write(state, &["sweepMaxKills", stage_id], json!(kills))?;
    }
    crate::backflow::advance(state, package, now, crate::backflow::Progress::Annihilation, fee)?;
    Ok(fee)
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
    let mut instance = stage_instance(state, stage_id);
    let max_kills = instance["maxKills"].i64_or_zero().max(0);
    if !instance["rewardStatus"].is_array() {
        instance["rewardStatus"] = json!([]);
    }
    let status = instance["rewardStatus"].as_array_mut().expect("array");
    status.resize(status.len().max(ladders.len()), json!(0));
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
    let all_claimed = !ladders.is_empty()
        && status[..ladders.len()]
            .iter()
            .all(|value| value.as_i64() == Some(1));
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

fn enum_type(package: &Package, value: i64) -> String {
    package
        .enum_name(ITEM_TYPE_ENUM, value)
        .unwrap_or("MATERIAL")
        .to_string()
}

fn bundle_of(package: &Package, bundle: Record<'_>) -> RewardBundle {
    RewardBundle {
        id: bundle.str("Id").unwrap_or("").to_string(),
        count: bundle.i64_or_zero("Count"),
        item_type: enum_type(package, bundle.i64_or_zero("Type")),
    }
}

fn bundles_of(package: &Package, list: Option<dtnext_data::List<'_>>) -> Vec<RewardBundle> {
    let list = some_or!(list, return Vec::new());
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        if let Some(bundle) = list.table(index) {
            out.push(bundle_of(package, bundle));
        }
    }
    out
}

struct Ladder {
    kill_cnt: i64,
    fee_add: i64,
    rewards: Vec<RewardBundle>,
}

fn ladders(package: &Package, stage_id: &str) -> RuleResult<Vec<Ladder>> {
    let record = package
        .record(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER, stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知剿灭委托：{stage_id}")))?;
    let list = some_or!(record.list("BreakLadders"), return Ok(Vec::new()));
    let mut out = Vec::with_capacity(list.len());
    for entry in list.records() {
        out.push(Ladder {
            kill_cnt: entry.i64_or_zero("KillCnt"),
            fee_add: entry.i64_or_zero("BreakFeeAdd"),
            rewards: bundles_of(package, entry.list("Rewards")),
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Default)]
pub struct BreakRewardOutcome {
    pub fee_add: i64,
    pub items: Vec<GrantedItem>,
    pub all_claimed: bool,
}
