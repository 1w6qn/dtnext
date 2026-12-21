use super::*;
use crate::ext::{ext_get, ext_set};

const FAMILY: &str = "CHECKIN_VS";

fn config<'a>(package: &'a Package, id: &str) -> Result<Record<'a>, RuleError> {
    detail(package, "VersusCheckInData", id).ok_or_else(|| RuleError::bad_request("活动没有签到对决配置"))
}

fn counter(activity: &Map<String, Value>, key: &str) -> i64 {
    activity.get(key).and_then(Value::as_i64).unwrap_or(0)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    totals: Option<&BTreeMap<String, i64>>,
) -> Result<(), RuleError> {
    let (start, end) = checkin_window(package, id, now)?;
    let config = config(package, id)?;
    let days = config.i64("VersusTotalDays").unwrap_or(0);
    let today = game_day_key(now);
    let day = today - game_day_key(start) + 1;
    let mut activity = activity_state(state, FAMILY, id)?;
    let previous_day = counter(&activity, "actDay");
    let day_path = ["checkinVs", id, "lastSignDay"];
    let mut last_sign_day = ext_get(state, &day_path);
    if last_sign_day.is_none()
        && previous_day == day
        && (counter(&activity, "todayVoteState") > 0
            || (counter(&activity, "signedCnt") > 0 && counter(&activity, "availSignCnt") == 0))
    {
        ext_set(state, &day_path, Value::from(today))?;
        last_sign_day = Some(Value::from(today));
    }
    let already = last_sign_day.and_then(|value| value.as_i64()).is_some_and(|last| last >= today);
    let next = counter(&activity, "signedCnt").saturating_add(1);
    let available = !already
        && now <= end
        && dict_int_entry(config, "CheckInDict", next).is_some();
    activity.insert("actDay".into(), Value::from(day));
    activity.insert("availSignCnt".into(), Value::from(i64::from(available)));
    activity.insert("canVote".into(), Value::Bool(available && day <= days));
    activity.entry("signedCnt").or_insert(Value::from(0));
    activity.entry("sweetVote").or_insert(Value::from(0));
    activity.entry("saltyVote").or_insert(Value::from(0));
    if previous_day != day {
        activity.insert("todayVoteState".into(), Value::from(0));
    }
    activity.entry("todayVoteState").or_insert(Value::from(0));
    let sweet = counter(&activity, "sweetVote");
    let salty = counter(&activity, "saltyVote");
    if day > days && counter(&activity, "voteRewardState") != 2 && (sweet > 0 || salty > 0) {
        activity.insert("voteRewardState".into(), Value::from(1));
    }
    activity.entry("voteRewardState").or_insert(Value::from(0));
    // Lua 使用 TasteChoice 表示全服领先方向。
    if let Some(totals) = totals {
        let sweet = totals.get("sweet").copied().unwrap_or(0);
        let salty = totals.get("salty").copied().unwrap_or(0);
        let result = if sweet >= salty { 1 } else { 2 };
        activity.insert("socialState".into(), Value::from(result));
    }
    activity.entry("socialState").or_insert(Value::from(1));
    write_activity(state, FAMILY, id, activity)
}

pub(super) fn sign(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    taste_choice: Option<i64>,
    totals: Option<&BTreeMap<String, i64>>,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, FAMILY)?;
    let choice = taste_choice
        .filter(|choice| matches!(choice, 0..=2))
        .ok_or_else(|| RuleError::bad_request("tasteChoice 必须为 0、1 或 2"))?;
    refresh(state, package, now, id, totals)?;
    let config = config(package, id)?;
    let mut activity = activity_state(state, FAMILY, id)?;
    if counter(&activity, "availSignCnt") == 0 {
        return Ok(response_field("items", &[]));
    }
    let can_vote = activity["canVote"].as_bool() == Some(true);
    if can_vote != (choice != 0) {
        return Err(RuleError::bad_request("当前签到阶段不接受该助威选项"));
    }
    let next = counter(&activity, "signedCnt") + 1;
    let row = dict_int_entry(config, "CheckInDict", next)
        .and_then(|row| row.table("Value"))
        .ok_or_else(|| RuleError::internal("签到对决档位无效"))?;
    let mut rewards = rewards_from_record(package, row, "RewardList")?;
    if choice != 0 {
        let key = if choice == 1 {
            "sweetVote"
        } else {
            "saltyVote"
        };
        activity.insert(key.into(), Value::from(counter(&activity, key) + 1));
        activity.insert("todayVoteState".into(), Value::from(choice));
        if let Some(totals) = totals {
            let sweet = totals
                .get("sweet")
                .copied()
                .unwrap_or(0)
                .saturating_add(i64::from(choice == 1));
            let salty = totals
                .get("salty")
                .copied()
                .unwrap_or(0)
                .saturating_add(i64::from(choice == 2));
            if sweet != salty {
                activity.insert(
                    "socialState".into(),
                    Value::from(if sweet > salty { 1 } else { 2 }),
                );
            }
        }
    }
    if counter(&activity, "voteRewardState") == 1 {
        let taste = match counter(&activity, "sweetVote").cmp(&counter(&activity, "saltyVote")) {
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => 2,
            std::cmp::Ordering::Equal => counter(&activity, "socialState"),
        };
        let reward = dict_int_entry(config, "TasteRewardDict", taste)
            .and_then(|entry| entry.table("Value"))
            .and_then(|row| row.table("RewardItem"))
            .ok_or_else(|| RuleError::internal("签到对决助威家具配置缺失"))?;
        rewards.push(reward_from_record(package, reward)?);
        activity.insert("voteRewardState".into(), Value::from(2));
    }
    let items = grant_activity_rewards(
        state,
        package,
        now,
        id,
        &rewards,
        Some(&flat_expiries(config)),
    )?;
    activity.insert("signedCnt".into(), Value::from(next));
    activity.insert("availSignCnt".into(), Value::from(0));
    activity.insert("canVote".into(), Value::Bool(false));
    ext_set(
        state,
        &["checkinVs", id, "lastSignDay"],
        Value::from(game_day_key(now)),
    )?;
    write_activity(state, FAMILY, id, activity)?;
    Ok(response_field("items", &items))
}
