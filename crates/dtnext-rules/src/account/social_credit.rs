//! 昨日信用与助战日计数；只修改玩家状态，不读取时钟、不做 IO。
//!
//! 领取仍由 `social_ops::receive_social_point` 处理。本模块的日标记和事件去重键
//! 全部位于隐藏分区 `dnExt.socialCredit`，不能投影到客户端 social 分区。
//! 新逻辑须使用新 WAL 事实或状态 patch；不能加入旧 op 的恢复分支。

use std::collections::BTreeMap;

use crate::reset::game_day_key;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::ext::{ext_get, ext_set};
use crate::RuleError;

const DAILY_PATH: &[&str] = &["socialCredit"];
const GAME_CONST_CLASS: &str = "clz_Torappu_GameDataConsts";
const BUILDING_CLASS: &str = "clz_Torappu_BuildingData";
const MAX_EVENT_ID_BYTES: usize = 256;

/// 宿舍公式由 PRTS「信用」oldid=410558 明确给出，并与官方包的10/50/5000交叉核对。
/// 这是已读取的第二方规则证据，不等于取得官方服务端源码或有效的原生日界抓包。
pub const DORM_CREDIT_FORMULA_VERIFIED: bool = true;

/// 官方内容包中的信用数值。没有内容包时不生成经济奖励。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialCreditConstants {
    pub use_assist_social_pt: i64,
    pub use_assist_max_count: i64,
    /// 次数 -> 该次被使用的信用。当前官方表仅 `{1:20}`。
    pub assist_be_used_social_pt: BTreeMap<i64, i64>,
    pub comfort_limit: i64,
    pub credit_guaranteed: i64,
    pub credit_ceiling: i64,
}

pub fn load_constants(package: &Package) -> Result<SocialCreditConstants, RuleError> {
    let game = package
        .root_record("gamedata_const", GAME_CONST_CLASS)
        .ok_or_else(|| RuleError::bad_request("缺少官方助战信用常量"))?;
    let building = package
        .root_record("building_data", BUILDING_CLASS)
        .ok_or_else(|| RuleError::bad_request("缺少官方宿舍信用常量"))?;
    let comfort_limit = building.i64("ComfortLimit").unwrap_or(0);
    if comfort_limit <= 0 {
        return Err(RuleError::bad_request("宿舍氛围上限必须大于零"));
    }
    let credit_guaranteed = building.i64("CreditGuaranteed").unwrap_or(0).max(0);
    let credit_ceiling = building.i64("CreditCeiling").unwrap_or(0).max(0);
    if credit_ceiling < credit_guaranteed {
        return Err(RuleError::bad_request("宿舍信用上限不能低于保底"));
    }
    let mut assist_be_used_social_pt = BTreeMap::new();
    if let Some(entries) = game.list("AssistBeUsedSocialPt") {
        for index in 0..entries.len() {
            let Some(entry) = entries.table(index) else {
                return Err(RuleError::bad_request("无效的被使用助战信用常量"));
            };
            let count = entry.i64("Key").unwrap_or(0);
            let amount = entry.i64("Value").unwrap_or(0);
            if count <= 0 || amount < 0 || assist_be_used_social_pt.insert(count, amount).is_some()
            {
                return Err(RuleError::bad_request("无效的被使用助战信用档位"));
            }
        }
    }
    Ok(SocialCreditConstants {
        use_assist_social_pt: game.i64("UseAssistSocialPt").unwrap_or(0).max(0),
        use_assist_max_count: game.i64("UseAssistSocialPtMaxCount").unwrap_or(0).max(0),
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
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DailyCreditOutcome {
    pub changed: bool,
    /// 无服务端日标记时只建立基线，不覆盖导入存档的已领/可领状态。
    pub initialized: bool,
    pub generated: bool,
    pub day: i64,
    /// 本次生成的奖励所属日；未生成时为 None。
    pub reward_day: Option<i64>,
    pub assist_amount: i64,
    pub comfort_amount: i64,
}

fn integer(object: &Map<String, Value>, key: &str) -> i64 {
    object.get(key).and_then(Value::as_i64).unwrap_or(0).max(0)
}

fn new_day(day: i64) -> Map<String, Value> {
    let mut object = Map::new();
    object.insert("day".into(), json!(day));
    object.insert("useCount".into(), json!(0));
    object.insert("beUsedCount".into(), json!(0));
    object.insert("useEventIds".into(), json!([]));
    object.insert("beUsedEventIds".into(), json!([]));
    object
}

/// 仅保留一天计数与去重摘要，不复制 previous/rewardDay，避免跨日递归累积。
fn day_summary(day: i64, source: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut summary = new_day(day);
    if let Some(source) = source {
        for key in ["useCount", "beUsedCount"] {
            summary.insert(key.into(), json!(integer(source, key)));
        }
        for key in ["useEventIds", "beUsedEventIds"] {
            if let Some(events) = source.get(key).and_then(Value::as_array) {
                summary.insert(key.into(), Value::Array(events.clone()));
            }
        }
    }
    summary
}

/// 以本次请求前的持久化宿舍计算昨日信用；改建/布置请求须先调用日结。
///
/// PRTS「信用」oldid=410558：每间 `10 + floor(氛围/125)`，上限50。
/// 官方包 Guaranteed=10、Ceiling=50、ComfortLimit=5000 与此吻合：
/// 125 = 5000/(50-10)。金额/上限/氛围上限读包，在整数域换算避免浮点重放差异。
/// CreditComfortFactor 的省略零值是旧客户端字段，不能代替已核对的现行公式。
pub fn dorm_credit(state: &mut PlayerState, constants: &SocialCreditConstants) -> i64 {
    dorm_credit_with_package(state, constants, None)
}

fn dorm_credit_with_package(
    state: &mut PlayerState,
    constants: &SocialCreditConstants,
    package: Option<&Package>,
) -> i64 {
    if constants.comfort_limit <= 0 || constants.credit_ceiling < constants.credit_guaranteed {
        return 0;
    }
    let Some(Value::Object(rooms)) = state.get(&["building", "rooms", "DORMITORY"]) else {
        return 0;
    };
    rooms.iter().fold(0i64, |total, (slot, room)| {
        let Some(room) = room.as_object() else {
            return total;
        };
        if package.is_some() && crate::diy::completed_dorm_level(state, slot) == Some(0) {
            return total;
        }
        let comfort = if package.is_some() {
            crate::diy::effective_dorm_comfort(state, package, slot)
        } else {
            integer(room, "comfort")
        }
        .min(constants.comfort_limit);
        let bonus = i128::from(comfort)
            * i128::from(constants.credit_ceiling - constants.credit_guaranteed)
            / i128::from(constants.comfort_limit);
        let amount = constants
            .credit_guaranteed
            .saturating_add(bonus as i64)
            .min(constants.credit_ceiling);
        total.saturating_add(amount)
    })
}

/// 只生成上一游戏日的助战与宿舍信用；跳过数日不会补发/累积多日奖励。
///
/// 首次加载仅建立当天基线。重复同日调用（包括领取后）与时间回拨完全不写。
/// 跨日未领的旧奖励被上一日替换；`first` 等已有原生字段保持原样。
/// 助战只采用恰好上一日的计数，旧日计数不会滚入昨日。
/// 昨日摘要保留到下一次跨日，供持久化助战事实在04:00后投递时补记。
pub fn refresh_daily(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<DailyCreditOutcome, RuleError> {
    let day = game_day_key(now);
    let mut out = DailyCreditOutcome {
        day,
        ..DailyCreditOutcome::default()
    };
    let saved = ext_get(state, DAILY_PATH).and_then(|value| value.as_object().cloned());
    let saved_day = saved
        .as_ref()
        .and_then(|value| value.get("day"))
        .and_then(Value::as_i64);
    let Some(saved_day) = saved_day else {
        out.changed = ext_set(state, DAILY_PATH, Value::Object(new_day(day)))?;
        out.initialized = true;
        return Ok(out);
    };
    if saved_day >= day {
        return Ok(out);
    }
    let constants = load_constants(package)?;
    let yesterday = day.saturating_sub(1);
    let saved = saved.expect("saved_day requires a saved object");
    let previous = day_summary(yesterday, (saved_day == yesterday).then_some(&saved));
    out.assist_amount = if saved_day == yesterday {
        constants.assist_amount(integer(&saved, "useCount"), integer(&saved, "beUsedCount"))
    } else {
        0
    };
    out.comfort_amount = dorm_credit_with_package(state, &constants, Some(package));
    let mut reward = state
        .get(&["social", "yesterdayReward"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    reward.entry("first").or_insert(json!(0));
    reward.insert("assistAmount".into(), json!(out.assist_amount));
    reward.insert("comfortAmount".into(), json!(out.comfort_amount));
    reward.insert(
        "canReceive".into(),
        json!(out.assist_amount > 0 || out.comfort_amount > 0),
    );
    state.set_value(&["social", "yesterdayReward"], Value::Object(reward))?;
    let mut today = new_day(day);
    today.insert("rewardDay".into(), json!(yesterday));
    today.insert("previous".into(), Value::Object(previous));
    ext_set(state, DAILY_PATH, Value::Object(today))?;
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
    /// 本次迟到投递实际追加的可领取信用；当天计数尚未日结时为0。
    pub reward_increment: i64,
    pub daily: DailyCreditOutcome,
}

/// 记录一个由调用方已确认有效的「使用助战」事实。event_id 须可从 WAL 稳定恢复。
pub fn record_assist_use(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
) -> Result<AssistCreditOutcome, RuleError> {
    record_assist_event(state, package, now, event_id, false)
}

/// 记录一个由调用方已确认有效的「本人的助战被使用」事实。
pub fn record_assist_be_used(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
) -> Result<AssistCreditOutcome, RuleError> {
    record_assist_event(state, package, now, event_id, true)
}

/// 接收持久化 outbox 中的「本人的助战被使用」事实，按发生日而非投递日计数。
///
/// 当天事件沿用普通计数；恰昨日事件只补入本服已生成的昨日奖励及摘要。
/// 未领取时增加助战差额、保留宿舍；已领取时仅重开助战差额，宿舍为0。
/// 初次导入没有 rewardDay/previous 生成事实，不能覆盖或推断旧档奖励。
/// 早于昨日、将来日期、时钟回拨、旧版本缺少摘要均不补，也不计入今天。
pub fn record_delivered_assist(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_ts: i64,
    event_id: &str,
) -> Result<AssistCreditOutcome, RuleError> {
    validate_event_id(event_id)?;
    let day = game_day_key(now);
    let event_day = game_day_key(event_ts);
    if event_day == day {
        return record_assist_be_used(state, package, now, event_id);
    }
    let constants = load_constants(package)?;
    let daily = refresh_daily(state, package, now)?;
    let mut out = AssistCreditOutcome {
        changed: daily.changed,
        daily,
        ..AssistCreditOutcome::default()
    };
    let yesterday = day.saturating_sub(1);
    if event_day != yesterday {
        return Ok(out);
    }
    let Some(Value::Object(mut today)) = ext_get(state, DAILY_PATH) else {
        return Ok(out);
    };
    if today.get("day").and_then(Value::as_i64) != Some(day)
        || today.get("rewardDay").and_then(Value::as_i64) != Some(yesterday)
    {
        return Ok(out);
    }
    let Some(mut previous) = today.get("previous").and_then(Value::as_object).cloned() else {
        return Ok(out);
    };
    if previous.get("day").and_then(Value::as_i64) != Some(event_day) {
        return Ok(out);
    }
    let count = integer(&previous, "beUsedCount").min(constants.be_used_max_count());
    let mut events = previous
        .get("beUsedEventIds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    out.count = count;
    let before = constants.assist_amount(integer(&previous, "useCount"), count);
    out.amount = before;
    if events.iter().any(|value| value.as_str() == Some(event_id)) {
        out.duplicate = true;
        return Ok(out);
    }
    if count >= constants.be_used_max_count() {
        return Ok(out);
    }
    out.count = count + 1;
    out.amount = constants.assist_amount(integer(&previous, "useCount"), out.count);
    out.reward_increment = out.amount.saturating_sub(before);
    if out.reward_increment > 0 {
        let Some(Value::Object(mut reward)) = state.get(&["social", "yesterdayReward"]) else {
            return Err(RuleError::bad_request("本服已生成的昨日信用奖励缺失"));
        };
        let can_receive = reward
            .get("canReceive")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| integer(&reward, "canReceive") != 0);
        let assist = if can_receive {
            integer(&reward, "assistAmount").saturating_add(out.reward_increment)
        } else {
            // 已领取过的宿舍和原助战金额不得重开；仅补这次未计入的助战差额。
            reward.insert("comfortAmount".into(), json!(0));
            out.reward_increment
        };
        reward.insert("assistAmount".into(), json!(assist));
        reward.insert("canReceive".into(), json!(true));
        state.set_value(&["social", "yesterdayReward"], Value::Object(reward))?;
    }
    events.push(json!(event_id));
    previous.insert("beUsedCount".into(), json!(out.count));
    previous.insert("beUsedEventIds".into(), Value::Array(events));
    today.insert("previous".into(), Value::Object(previous));
    ext_set(state, DAILY_PATH, Value::Object(today))?;
    out.changed = true;
    out.counted = true;
    Ok(out)
}

fn validate_event_id(event_id: &str) -> Result<(), RuleError> {
    if event_id.is_empty() || event_id.len() > MAX_EVENT_ID_BYTES {
        return Err(RuleError::bad_request(
            "助战信用事实缺少稳定事件标识或标识过长",
        ));
    }
    Ok(())
}

fn record_assist_event(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    event_id: &str,
    be_used: bool,
) -> Result<AssistCreditOutcome, RuleError> {
    validate_event_id(event_id)?;
    let constants = load_constants(package)?;
    let daily = refresh_daily(state, package, now)?;
    let mut out = AssistCreditOutcome {
        changed: daily.changed,
        daily,
        ..AssistCreditOutcome::default()
    };
    let Some(Value::Object(mut today)) = ext_get(state, DAILY_PATH) else {
        return Ok(out);
    };
    if today.get("day").and_then(Value::as_i64) != Some(game_day_key(now)) {
        // 业务时间回拨或迟到的旧日事实不能改写较新的计数。
        return Ok(out);
    }
    let (count_key, events_key, limit) = if be_used {
        (
            "beUsedCount",
            "beUsedEventIds",
            constants.be_used_max_count(),
        )
    } else {
        ("useCount", "useEventIds", constants.use_assist_max_count)
    };
    let count = integer(&today, count_key).min(limit);
    let mut events = today
        .get(events_key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    out.count = count;
    out.amount =
        constants.assist_amount(integer(&today, "useCount"), integer(&today, "beUsedCount"));
    if events.iter().any(|value| value.as_str() == Some(event_id)) {
        out.duplicate = true;
        return Ok(out);
    }
    if count >= limit {
        return Ok(out);
    }
    events.push(json!(event_id));
    today.insert(events_key.into(), Value::Array(events));
    out.count = count + 1;
    today.insert(count_key.into(), json!(out.count));
    out.amount =
        constants.assist_amount(integer(&today, "useCount"), integer(&today, "beUsedCount"));
    ext_set(state, DAILY_PATH, Value::Object(today))?;
    out.changed = true;
    out.counted = true;
    Ok(out)
}
