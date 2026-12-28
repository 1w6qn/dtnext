use dtnext_rules_core::prelude::*;
use super::*;
use crate::ext::{ext_get, ext_set};

const FAMILY: &str = "CHECKIN_VS";

fn config<'a>(package: &'a Package, id: &str) -> RuleResult<Record<'a>> {
    detail(package, "VersusCheckInData", id).or_bad_request("活动没有签到对决配置")
}

fn counter(activity: &Map<String, Value>, key: &str) -> i64 {
    activity.get(key).and_then(Value::as_i64).unwrap_or(0)
}

pub(super) fn prepare<'a>(
    state: &mut PlayerState,
    event: Event<'a>,
    totals: Option<&BTreeMap<String, i64>>,
) -> RuleResult<PreparedCheckin<'a, Record<'a>>> {
    let Event { package, now, id } = event;
    let (start, end) = checkin_window(package, id, now)?;
    let config = config(package, id)?;
    let days = config.require_i64("VersusTotalDays")?;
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
    Ok(PreparedCheckin { id, family: FAMILY, config, activity })
}

pub(super) fn sign<'a>(
    state: &mut PlayerState,
    event: Event<'a>,
    taste_choice: Option<i64>,
    totals: Option<&BTreeMap<String, i64>>,
) -> RuleResult<CheckinOutcome<'a>> {
    let Event { package, now, id } = event;
    require_type(package, id, FAMILY)?;
    let choice = taste_choice
        .filter(|choice| matches!(choice, 0..=2)).or_bad_request("tasteChoice 必须为 0、1 或 2")?;
    let mut checkin = prepare(state, event, totals)?;
    let config = checkin.config;
    let activity = &mut checkin.activity;
    if counter(activity, "availSignCnt") == 0 {
        checkin.save(state)?;
        return Ok(response_field("items", &[]).into());
    }
    let can_vote = activity["canVote"].as_bool() == Some(true);
    RuleError::reject_if(can_vote != (choice != 0), "当前签到阶段不接受该助威选项")?;
    let next = counter(activity, "signedCnt") + 1;
    let row = dict_int_entry(config, "CheckInDict", next)
        .and_then(|row| row.table("Value")).or_internal("签到对决档位无效")?;
    let mut rewards = rewards_from_record(package, row, "RewardList")?;
    let vote = match choice {
        1 => Some(("sweetVote", "sweet")),
        2 => Some(("saltyVote", "salty")),
        _ => None,
    };
    if let Some((key, _)) = vote {
        activity.insert(key.into(), Value::from(counter(activity, key) + 1));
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
    if counter(activity, "voteRewardState") == 1 {
        let taste = match counter(activity, "sweetVote").cmp(&counter(activity, "saltyVote")) {
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => 2,
            std::cmp::Ordering::Equal => counter(activity, "socialState"),
        };
        let reward = dict_int_entry(config, "TasteRewardDict", taste)
            .and_then(|entry| entry.table("Value"))
            .and_then(|row| row.table("RewardItem")).or_internal("签到对决助威家具配置缺失")?;
        rewards.push(reward_from_record(package, reward)?);
        activity.insert("voteRewardState".into(), Value::from(2));
    }
    let items = event.grant(state, &rewards, Some(&flat_expiries(config)))?;
    activity.insert("signedCnt".into(), Value::from(next));
    activity.insert("availSignCnt".into(), Value::from(0));
    activity.insert("canVote".into(), Value::Bool(false));
    ext_set(
        state,
        &["checkinVs", id, "lastSignDay"],
        Value::from(game_day_key(now)),
    )?;
    checkin.save(state)?;
    state.record_rule("领取当日签到对决奖励");
    Ok(CheckinOutcome {
        fields: Value::Object(response_field("items", &items)),
        vote: vote.map(|(_, counter)| (id, counter)),
    })
}
