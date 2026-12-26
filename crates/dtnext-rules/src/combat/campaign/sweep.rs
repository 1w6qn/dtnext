use super::*;

#[derive(Debug, Clone, Default)]
pub struct SweepOutcome {
    pub result: i64,
    pub current_fee_before: i64,
    pub current_fee_after: i64,
    pub diamond_rewards: Vec<GrantedItem>,
    pub rewards: Vec<GrantedItem>,
    pub ap_return: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
}

fn reject_sweep(before: i64) -> SweepOutcome {
    SweepOutcome {
        result: 1,
        current_fee_before: before,
        current_fee_after: before,
        ..SweepOutcome::default()
    }
}

struct AgentCard {
    item_id: String,
    instance: String,
    count: i64,
}

impl AgentCard {
    fn choose(state: &mut PlayerState, item_id: &str, inst_id: Option<i64>, now: i64) -> Option<Self> {
        let available = |row: dtnext_state::ObjectRow<'_>| {
            let count = row.get_i64("count")?;
            let expires = row.get_i64("ts").filter(|ts| *ts > 0);
            (count > 0 && expires.is_none_or(|ts| ts > now)).then_some((expires.unwrap_or(i64::MAX), count))
        };
        let (instance, count) = if let Some(id) = inst_id {
            if id < 0 {
                return None;
            }
            let mut key = id.to_string();
            if id == 0 && !state.contains(&["consumable", item_id, "0"]) {
                key.clear();
            }
            let (_, count) = available(state.object_row(&["consumable", item_id, &key])?)?;
            (key, count)
        } else {
            let (_, key, count) = state.object_rows(&["consumable", item_id])?
                .filter_map(|(key, row)| {
                    let (expires, count) = available(row)?;
                    Some((expires, key.as_ref(), count))
                })
                .min()?;
            (key.to_owned(), count)
        };
        Some(Self { item_id: item_id.to_owned(), instance, count })
    }

    fn consume(self, state: &mut PlayerState) -> RuleResult {
        state.set_i64(&["consumable", &self.item_id, &self.instance, "count"], self.count - 1)?;
        Ok(())
    }
}

enum CardSelection<'a> {
    Preview,
    Requested { item_id: &'a str, inst_id: Option<i64> },
}

impl CardSelection<'_> {
    fn resolve(self, state: &mut PlayerState, package: &Package, now: i64) -> Result<AgentCard, &'static str> {
        let is_card = |id: &str| {
            dtnext_rules_core::item::item_type_name(package, id).as_deref() == Some("EXTERMINATION_AGENT")
        };
        match self {
            Self::Preview => state.object_keys(&["consumable"]).unwrap_or_default().into_iter()
                .filter(|id| is_card(id))
                .find_map(|id| AgentCard::choose(state, &id, None, now))
                .ok_or("缺少可用的剿灭代理卡"),
            Self::Requested { item_id, inst_id } if is_card(item_id) =>
                AgentCard::choose(state, item_id, inst_id, now).ok_or("没有可用的代理卡，或代理卡已过期"),
            Self::Requested { .. } => Err("缺少可用的剿灭代理卡"),
        }
    }
}

struct SweepPlan {
    card: AgentCard,
    ap_cost: i64,
    ap_return: i64,
    kills: i64,
    gain: CampaignGain,
    gained: i64,
}

fn sweep_plan(
    period: &CampaignPeriod<'_>,
    state: &mut PlayerState,
    stage_id: &str,
    selection: CardSelection<'_>,
) -> Result<SweepPlan, &'static str> {
    let package = period.package;
    let now = period.now;
    let remaining = period.budget.remaining();
    let stage = period.stage(stage_id).map_err(|_| "剿灭委托未开放，或轮换期已结束")?;
    check_campaign_unlock(state, package, stage.kind, stage_id).map_err(|_| "请先完成剿灭前置主线和关卡条件")?;
    let sweep_start = campaign_root(package)
        .and_then(|root| root.table("CampaignConstTable"))
        .and_then(|table| table.i64("SweepStartTime"))
        .ok_or("剿灭代理开放时间缺失")?;
    if stage.kind == CampaignStageKind::Training {
        return Err("演习委托不可扫荡");
    }
    if now < sweep_start {
        return Err("当前活动期尚未开放扫荡");
    }
    if remaining <= 0 {
        return Err("本周合成玉额度已满");
    }
    let kills = state.get_i64_or_zero(&[CAMPAIGN, "sweepMaxKills", stage_id]);
    if kills <= 0 {
        return Err("缺少本关有效歼灭记录，请先完成实际委托");
    }
    let card = selection.resolve(state, package, now)?;
    let record = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id).ok_or("内容包缺少此委托")?;
    let ap_cost = record.i64("ApCost").filter(|&n| n >= 0).ok_or("剿灭理智消耗无效")?;
    if dtnext_rules_core::item::current_ap(state, Some(package), now) < ap_cost {
        return Err("理智不足，需先达到本关开战消耗");
    }
    let gains = stage.gains;
    let Some(mut gain) = gains
        .iter()
        .rev()
        .find(|gain| gain.kill_cnt <= kills)
        .copied()
    else {
        return Err("未达到可领取的击杀档位");
    };
    if gain.diamond_shd <= 0 {
        return Err("当前歼灭记录没有可领取的合成玉");
    }
    // 本周只需较低收益档即可封顶时，按该档返还理智，避免仍收取全歼理智。
    if let Some(lower) = gains
        .iter()
        .find(|candidate| candidate.kill_cnt <= gain.kill_cnt && candidate.diamond_shd >= remaining)
    {
        gain = *lower;
    }
    let gained = gain.diamond_shd.min(remaining);
    let ap_return = gain.ap_return.min(ap_cost);
    Ok(SweepPlan { card, ap_cost, ap_return, kills, gain, gained })
}

pub(crate) fn sweep_preview(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> String {
    let Ok(period) = CampaignPeriod::load(state, package, now) else {
        return "剿灭排期无法核对".to_owned();
    };
    match sweep_plan(&period, state, id, CardSelection::Preview) {
        Ok(plan) => format!("当前歼灭 {} · 合成玉 +{} · 净耗 {} 理智、1 张代理卡",
            plan.kills, plan.gained, plan.ap_cost - plan.ap_return),
        Err(reason) => reason.to_owned(),
    }
}

pub fn battle_sweep(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    item_id: &str,
    inst_id: Option<i64>,
) -> RuleResult<SweepOutcome> {
    let mut period = CampaignPeriod::load(state, package, now)?;
    let before = period.budget.current;
    let selection = CardSelection::Requested { item_id, inst_id };
    let Ok(SweepPlan { card, ap_cost, ap_return, kills, gain, gained }) = sweep_plan(&period, state, stage_id, selection)
    else {
        return Ok(reject_sweep(before));
    };
    card.consume(state)?;
    if ap_cost > 0 {
        dtnext_rules_core::item::grant_ap(state, Some(package), now, ap_return - ap_cost)?;
        crate::mission_progress::on_cost_ap(state, package, ap_cost - ap_return)?;
    }
    crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
        stage_id,
        started_at: now,
        ap_spent: ap_cost - ap_return,
        rank: 3,
        kills,
        campaign: true,
        squad: &Value::Null,
    })?;
    period.budget.earn(gained);
    let after = period.budget.current;
    period.commit(state)?;
    crate::backflow::advance(state, package, now, crate::backflow::Progress::Annihilation, gained)?;
    crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap_cost - ap_return)?;
    let diamond_rewards = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4003", gained, "DIAMOND_SHD")],
    )?;
    let rewards = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4001", gain.gold_gain, "GOLD")],
    )?;
    crate::battle::grant_player_exp(state, package, now, gain.exp_gain)?;
    Ok(SweepOutcome {
        result: 0,
        current_fee_before: before,
        current_fee_after: after,
        diamond_rewards,
        rewards,
        ap_return,
        exp_gain: gain.exp_gain,
        gold_gain: gain.gold_gain,
    })
}
