use std::collections::BTreeMap;
use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::tables::BUILDING_TABLE;
use crate::reset::game_day_key;
use dtnext_rules_core::prelude::*;
use crate::ext::{ext_get, ext_get_i64, ext_set};

const DAILY: &str = "socialCredit";
pub(crate) const YESTERDAY_REWARD: &[&str] = &["social", "yesterdayReward"];
const MAX_EVENT_ID_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialCreditConstants {
    pub use_assist_social_pt: i64,
    pub use_assist_max_count: i64,
    // 键是第几次被使用，值是该次获得的信用。
    pub assist_be_used_social_pt: BTreeMap<i64, i64>,
    pub comfort_limit: i64,
    pub credit_guaranteed: i64,
    pub credit_ceiling: i64,
}

pub fn load_constants(package: &Package) -> RuleResult<SocialCreditConstants> {
    let game = package
        .root(GAME_DATA_TABLE).or_bad_request("缺少官方助战信用常量")?;
    let building = package
        .root(BUILDING_TABLE).or_bad_request("缺少官方宿舍信用常量")?;
    let comfort_limit = building.require_i64("ComfortLimit")?;
    RuleError::reject_if(comfort_limit <= 0, "宿舍氛围上限必须大于零")?;
    let credit_guaranteed = building.require_i64("CreditGuaranteed")?.max(0);
    let credit_ceiling = building.require_i64("CreditCeiling")?.max(0);
    RuleError::reject_if(credit_ceiling < credit_guaranteed, "宿舍信用上限不能低于保底")?;
    let mut assist_be_used_social_pt = BTreeMap::new();
    {
        let entries = game.list("AssistBeUsedSocialPt").or_internal("缺少被使用助战信用档位")?;
        for index in 0..entries.len() {
            let entry = entries.table(index).or_bad_request("无效的被使用助战信用常量")?;
            let count = entry.i64("Key").or_internal("助战信用档位缺少次数")?;
            let amount = entry.i64("Value").or_internal("助战信用档位缺少信用点数")?;
            if count <= 0 || amount < 0 || assist_be_used_social_pt.insert(count, amount).is_some()
            {
                return Err(RuleError::bad_request("无效的被使用助战信用档位"));
            }
        }
    }
    Ok(SocialCreditConstants {
        use_assist_social_pt: game.require_i64("UseAssistSocialPt")?.max(0),
        use_assist_max_count: game.require_i64("UseAssistSocialPtMaxCount")?.max(0),
        assist_be_used_social_pt,
        comfort_limit,
        credit_guaranteed,
        credit_ceiling,
    })
}

impl SocialCreditConstants {
    pub fn be_used_max_count(&self) -> i64 {
        self.assist_be_used_social_pt
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
    }

    pub fn assist_amount(&self, use_count: i64, be_used_count: i64) -> i64 {
        let used = use_count
            .clamp(0, self.use_assist_max_count)
            .saturating_mul(self.use_assist_social_pt);
        let received = self
            .assist_be_used_social_pt
            .range(..=be_used_count.max(0))
            .fold(0i64, |total, (_, amount)| total.saturating_add(*amount));
        used.saturating_add(received)
    }

    fn day_assist_amount(&self, summary: &Map<String, Value>) -> i64 {
        self.assist_amount(integer(summary, "useCount"), integer(summary, "beUsedCount"))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DailyCreditOutcome {
    pub changed: bool,
    /// 无服务端日标记时只建立基线，不覆盖导入存档的已领/可领状态。
    pub initialized: bool,
    pub generated: bool,
    pub day: i64,
    pub reward_day: Option<i64>,
    pub assist_amount: i64,
    pub comfort_amount: i64,
}

fn integer(object: &Map<String, Value>, key: &str) -> i64 {
    object.get(key).and_then(Value::as_i64).unwrap_or(0).max(0)
}

/// 仅保留一天计数与去重摘要，不复制 previous/rewardDay，避免跨日递归累积。
fn day_summary(day: i64, source: Option<Value>) -> Map<String, Value> {
    let mut source = match source {
        Some(Value::Object(source)) => source,
        _ => Map::new(),
    };
    let mut summary = Map::new();
    summary.insert("day".into(), json!(day));
    for key in ["useCount", "beUsedCount"] {
        summary.insert(key.into(), json!(integer(&source, key)));
    }
    for key in ["useEventIds", "beUsedEventIds"] {
        let events = source.remove(key).filter(Value::is_array).unwrap_or_else(|| json!([]));
        summary.insert(key.into(), events);
    }
    summary
}

// 改建、布置前须先按旧宿舍日结。PRTS「信用」每间保底 10，每 125 氛围加 1，上限 50。
// 用内容包上下限做整数换算，旧字段 CreditComfortFactor 可能省略为零。
fn dorm_credit(
    state: &mut PlayerState,
    constants: &SocialCreditConstants,
    package: &Package,
) -> RuleResult<i64> {
    let Some(Value::Object(rooms)) = state.get(&["building", "rooms", "DORMITORY"]) else {
        return Ok(0);
    };
    rooms.iter().try_fold(0i64, |total, (slot, room)| {
        if !room.is_object() || crate::diy::completed_dorm_level(state, slot) == Some(0) {
            return Ok(total);
        }
        let comfort = crate::diy::effective_dorm_comfort(state, Some(package), slot)?
            .min(constants.comfort_limit);
        let bonus = i128::from(comfort)
            * i128::from(constants.credit_ceiling - constants.credit_guaranteed)
            / i128::from(constants.comfort_limit);
        let amount = constants
            .credit_guaranteed
            .saturating_add(bonus as i64)
            .min(constants.credit_ceiling);
        Ok(total.saturating_add(amount))
    })
}

// 只结算昨日，跳过多日不累积。保留昨日摘要供 04:00 后投递的助战补记。
pub fn refresh_daily(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<DailyCreditOutcome> {
    refresh_day(state, package, game_day_key(now), None)
}

fn refresh_day(
    state: &mut PlayerState,
    package: &Package,
    day: i64,
    constants: Option<&SocialCreditConstants>,
) -> RuleResult<DailyCreditOutcome> {
    let mut out = DailyCreditOutcome {
        day,
        ..DailyCreditOutcome::default()
    };
    let saved_day = match ext_get_i64(state, &[DAILY, "day"]) {
        Some(saved) => saved,
        None => {
            let from = crate::reset::imported_day(state).unwrap_or(day);
            if from >= day {
                out.changed = ext_set(state, &[DAILY], Value::Object(day_summary(from, None)))?;
                out.initialized = true;
            }
            from
        }
    };
    if saved_day >= day {
        return Ok(out);
    }
    let constants = match constants {
        Some(constants) => constants,
        None => &load_constants(package)?,
    };
    let yesterday = day.saturating_sub(1);
    let saved = if saved_day == yesterday { ext_get(state, &[DAILY]) } else { None };
    let previous = day_summary(yesterday, saved);
    out.assist_amount = constants.day_assist_amount(&previous);
    out.comfort_amount = dorm_credit(state, constants, package)?;
    let mut reward = match state.get(YESTERDAY_REWARD) {
        Some(Value::Object(reward)) => reward,
        _ => Map::new(),
    };
    reward.entry("first").or_insert(json!(0));
    reward.insert("assistAmount".into(), json!(out.assist_amount));
    reward.insert("comfortAmount".into(), json!(out.comfort_amount));
    reward.insert(
        "canReceive".into(),
        json!(out.assist_amount > 0 || out.comfort_amount > 0),
    );
    state.set_value(YESTERDAY_REWARD, Value::Object(reward))?;
    let mut today = day_summary(day, None);
    today.insert("rewardDay".into(), json!(yesterday));
    today.insert("previous".into(), Value::Object(previous));
    ext_set(state, &[DAILY], Value::Object(today))?;
    out.changed = true;
    out.generated = true;
    out.reward_day = Some(yesterday);
    Ok(out)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssistCreditOutcome {
    pub changed: bool,
    pub counted: bool,
    pub duplicate: bool,
    pub count: i64,
    pub amount: i64,
    pub reward_increment: i64,
    pub daily: DailyCreditOutcome,
}

enum AssistEvent {
    Use,
    BeUsed { at: i64 },
}

pub fn record_assist_use(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
) -> RuleResult<AssistCreditOutcome> {
    record_assist_event(state, package, now, event_id, AssistEvent::Use)
}

pub fn record_assist_be_used(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
) -> RuleResult<AssistCreditOutcome> {
    record_delivered_assist(state, package, now, now, event_id)
}

pub fn record_delivered_assist(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_ts: i64,
    event_id: &str,
) -> RuleResult<AssistCreditOutcome> {
    record_assist_event(state, package, now, event_id, AssistEvent::BeUsed { at: event_ts })
}

fn record_assist_event(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
    event: AssistEvent,
) -> RuleResult<AssistCreditOutcome> {
    RuleError::reject_if(event_id.is_empty() || event_id.len() > MAX_EVENT_ID_BYTES, "助战信用事实缺少稳定事件标识或标识过长")?;
    let constants = load_constants(package)?;
    let day = game_day_key(now);
    let daily = refresh_day(state, package, day, Some(&constants))?;
    let mut out = AssistCreditOutcome {
        changed: daily.changed,
        daily,
        ..AssistCreditOutcome::default()
    };
    let (event_day, count_key, events_key, limit) = match event {
        AssistEvent::Use => (day, "useCount", "useEventIds", constants.use_assist_max_count),
        AssistEvent::BeUsed { at } =>
            (game_day_key(at), "beUsedCount", "beUsedEventIds", constants.be_used_max_count()),
    };
    let Some(Value::Object(mut today)) = ext_get(state, &[DAILY]) else {
        return Ok(out);
    };
    if today.field_i64("day") != Some(day) {
        return Ok(out);
    }
    // 迟到事件仅能补记到本服生成的昨日奖励及摘要，不能覆盖导入存档。
    let summary = if event_day == day {
        &mut today
    } else {
        if event_day != day.saturating_sub(1) || today.field_i64("rewardDay") != Some(event_day) {
            return Ok(out);
        }
        let Some(previous) = today.get_mut("previous").and_then(Value::as_object_mut)
            .filter(|previous| previous.field_i64("day") == Some(event_day))
        else {
            return Ok(out);
        };
        previous
    };
    out.count = integer(summary, count_key).min(limit);
    out.amount = constants.day_assist_amount(summary);
    let mut events = match summary.get_mut(events_key).map(Value::take) {
        Some(Value::Array(events)) => events,
        _ => Vec::new(),
    };
    if events.iter().any(|value| value.as_str() == Some(event_id)) {
        out.duplicate = true;
        return Ok(out);
    }
    if out.count >= limit {
        return Ok(out);
    }
    out.count += 1;
    events.push(json!(event_id));
    summary.insert(events_key.into(), Value::Array(events));
    summary.insert(count_key.into(), json!(out.count));
    let before = out.amount;
    out.amount = constants.day_assist_amount(summary);
    if event_day != day {
        out.reward_increment = out.amount.saturating_sub(before);
        if out.reward_increment > 0 {
            supplement_yesterday_reward(state, out.reward_increment)?;
        }
    }
    ext_set(state, &[DAILY], Value::Object(today))?;
    out.changed = true;
    out.counted = true;
    Ok(out)
}

fn supplement_yesterday_reward(state: &mut PlayerState, increment: i64) -> RuleResult {
    let Some(Value::Object(mut reward)) = state.get(YESTERDAY_REWARD) else {
        return Err(RuleError::bad_request("本服已生成的昨日信用奖励缺失"));
    };
    let assist = if reward.get("canReceive") == Some(&Value::Bool(true)) {
        integer(&reward, "assistAmount").saturating_add(increment)
    } else {
        // 已领取过的宿舍和原助战金额不得重开，仅补这次未计入的助战差额。
        reward.insert("comfortAmount".into(), json!(0));
        increment
    };
    reward.insert("assistAmount".into(), json!(assist));
    reward.insert("canReceive".into(), json!(true));
    state.set_value(YESTERDAY_REWARD, Value::Object(reward))?;
    Ok(())
}
