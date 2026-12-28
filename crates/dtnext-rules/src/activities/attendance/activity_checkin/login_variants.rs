use dtnext_rules_core::prelude::*;
use super::{
    activity_state, activity_window, checkin_window, detail, flat_expiries, game_day_key, granted_json,
    json_reward, orundum_receipt, require_dyn_act_config, require_type,
    response_field, rewards_from_record, write_activity, Event, HISTORY,
};
use crate::random;

const PRAY: &str = "PRAY_ONLY";
const UNIQUE: &str = "UNIQUE_ONLY";
const PRAY_DAYS: i64 = 14;
const PRAY_DAILY: usize = 2;
const PRAY_BONUS_THRESHOLD: i64 = 400;
// 公告公开了奖额档位，内容包只配置签位数和展示文案。各档暂按等概率抽取。
const PRAY_AMOUNTS: [i64; 6] = [200, 300, 400, 500, 600, 800];

fn pray_counter(activity: &Map<String, Value>, key: &str, initial: i64) -> RuleResult<i64> {
    match activity.get(key) {
        None => Ok(initial),
        Some(value) => value
            .as_i64()
            .filter(|value| *value >= initial)
            .ok_or_else(|| RuleError::internal(format!("祈愿状态 {key} 无效"))),
    }
}

fn pray_state(state: &mut PlayerState, activity_id: &str, now: i64) -> RuleResult<Map<String, Value>> {
    let mut activity = activity_state(state, PRAY, activity_id)?;
    let last_ts = pray_counter(&activity, "lastTs", -1)?;
    RuleError::reject_if(last_ts > now, "当前时间早于上次祈愿")?;

    let day = game_day_key(now);
    let last_day = game_day_key(last_ts);
    if last_ts > 0 && last_day == day {
        return Ok(activity);
    }

    let extra_count = i64::from(
        last_ts > 0 && last_day == day - 1 && pray_counter(&activity, "extraCount", 0)? > 0,
    );
    let pray_count = pray_counter(&activity, "prayCount", 0)?;
    let insure_count = pray_counter(&activity, "insureCount", 0)?;
    activity.extend([
        ("lastTs".into(), Value::from(last_ts)),
        ("extraCount".into(), Value::from(extra_count)),
        (
            "prayDaily".into(),
            Value::from(PRAY_DAILY as i64 + extra_count),
        ),
        ("praying".into(), Value::from(0)),
        ("insureCount".into(), Value::from(insure_count)),
        ("prayCount".into(), Value::from(pray_count)),
        ("prayMax".into(), Value::from(0)),
        ("prayMaxIndex".into(), Value::from(-1)),
        ("prayArray".into(), Value::Array(Vec::new())),
    ]);
    Ok(activity)
}

fn pray_window(package: &Package, activity_id: &str, now: i64) -> RuleResult {
    let (start, end) = checkin_window(package, activity_id, now)?;
    if now > end || game_day_key(now) - game_day_key(start) >= PRAY_DAYS {
        return Err(RuleError::bad_request("当前不在可祈愿时间内"));
    }
    Ok(())
}

pub(super) fn refresh_pray(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult {
    pray_window(package, activity_id, now)?;
    let activity = pray_state(state, activity_id, now)?;
    write_activity(state, PRAY, activity_id, activity)
}

fn pray_choices(
    choices: Option<&[Option<i64>]>,
    daily: usize,
    slot_count: i64,
) -> RuleResult<Vec<i64>> {
    let choices = choices
        .filter(|choices| choices.len() == daily).or_bad_request("prayArray 必须用尽当日选签次数")?;
    let mut indices = Vec::with_capacity(daily);
    for choice in choices {
        let index = choice
            .filter(|index| (0..slot_count).contains(index) && !indices.contains(index))
            .or_bad_request("prayArray 必须使用互不重复的有效零基索引")?;
        indices.push(index);
    }
    Ok(indices)
}

pub(super) fn pray_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    pray_array: Option<&[Option<i64>]>,
    mut seed: u64,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id: activity_id } = event;
    require_type(package, activity_id, PRAY)?;
    pray_window(package, activity_id, now)?;
    let config = require_dyn_act_config(package, activity_id)?;
    let slot_count = config.field_i64("slotCount")
        .or_else(|| config.field_i64("poolCount"))
        .filter(|count| *count > PRAY_DAILY as i64).or_internal("祈愿配置缺少有效签位数")?;
    let mut activity = pray_state(state, activity_id, now)?;
    let daily = activity["prayDaily"]
        .as_u64()
        .filter(|daily| (PRAY_DAILY as u64..=PRAY_DAILY as u64 + 1).contains(daily))
        .or_internal("祈愿当日选签次数无效")? as usize;
    let choices = pray_choices(pray_array, daily, slot_count)?;
    if activity["praying"].as_i64() == Some(1) || activity["praying"].as_bool() == Some(true) {
        let count = activity["prayMax"]
            .as_i64().filter(|count| *count > 0).or_internal("已领取祈愿缺少奖励数量")?;
        return Ok(response_field("rewards", &[orundum_receipt(count)]));
    }
    let pray_count = pray_counter(&activity, "prayCount", 0)?;
    let insure_count = pray_counter(&activity, "insureCount", 0)?;

    let mut revealed = Vec::with_capacity(choices.len());
    let mut best = (0, -1);
    for index in choices {
        let roll = random::next_u64(&mut seed);
        let amount = PRAY_AMOUNTS[(roll % PRAY_AMOUNTS.len() as u64) as usize];
        revealed.push(json!({ "index": index, "count": amount }));
        if amount > best.0 {
            best = (amount, index);
        }
    }
    let (best_amount, best_index) = best;
    let extra = i64::from(best_amount < PRAY_BONUS_THRESHOLD);

    let items = event.grant_orundum(state, best_amount)?;
    activity.extend([
        ("lastTs".into(), Value::from(now)),
        ("extraCount".into(), Value::from(extra)),
        ("praying".into(), Value::from(1)),
        (
            "insureCount".into(),
            Value::from(insure_count.saturating_add(1 - extra)),
        ),
        (
            "prayCount".into(),
            Value::from(pray_count.saturating_add(daily as i64)),
        ),
        ("prayMax".into(), Value::from(best_amount)),
        ("prayMaxIndex".into(), Value::from(best_index)),
        ("prayArray".into(), Value::Array(revealed)),
    ]);
    write_activity(state, PRAY, activity_id, activity)?;
    Ok(response_field("rewards", &items))
}

pub(super) fn refresh_unique(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult {
    activity_window(package, activity_id, now)?;
    let path = ["activity", UNIQUE, activity_id, "reward"];
    if !state.contains(&path) {
        state.set_i64(&path, HISTORY.ready)?;
    }
    Ok(())
}

fn has_reward_item(state: &mut PlayerState, reward: &RewardBundle) -> bool {
    let id = reward.id.as_str();
    let item_type = reward.item_type.as_str();
    if let Some(field) = dtnext_rules_core::item::status_field(item_type) {
        return state.get_i64_or_zero(&["status", field]) > 0;
    }
    match item_type {
        "CHAR" => dtnext_rules_core::special_operator::owned_instance(state, id).is_some(),
        "FURN" => {
            state.get_i64_or_zero(&["building", "furniture", id, "count"])
                > 0
        }
        "CHAR_SKIN" => state.get_i64_or_zero(&["skin", "characterSkins", id]) > 0,
        "PLAYER_AVATAR" => state.contains(&["avatar", "avatar_icon", id]),
        "MAGAZINE_LEAF" => state.contains(&["gallery", "leafMap", id]),
        "STICKER" => state.contains(&["gallery", "stickerMap", id]),
        _ if dtnext_rules_core::item::is_consumable_type(item_type) => state
            .object_rows(&["consumable", id])
            .into_iter().flatten()
            .any(|(_, item)| item.get_i64_or_zero("count") > 0),
        _ => state.inventory_count(id) > 0,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Login {
    Standard,
    Unique,
}

pub(super) fn login_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    login: Login,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    let (family, rule) = match login {
        Login::Standard => ("LOGIN_ONLY", "领取活动登录奖励"),
        Login::Unique => (UNIQUE, "按持有情况领取唯一登录奖励"),
    };
    require_type(package, id, family)?;
    activity_window(package, id, now)?;
    let path = ["activity", family, id, "reward"];
    let marker = match login {
        Login::Standard => state.get_i64(&path),
        Login::Unique => state.object_row(&path)
            .map(|value| value.as_i64().or_internal("唯一登录奖励领取标记无效")).transpose()?,
    };
    if marker == Some(HISTORY.claimed) {
        return Ok(response_field("reward", &[]));
    }
    let items = match login {
        Login::Standard => {
            let config = detail(package, "DefaultLoginData", id)
                .ok_or_else(|| RuleError::bad_request(format!("活动 {id} 没有登录奖励配置")))?;
            let rewards = rewards_from_record(package, config, "ItemList")?;
            granted_json(&event.grant(state, &rewards, Some(&flat_expiries(config)))?)
        }
        Login::Unique => grant_unique(state, event)?,
    };
    crate::reward_claim::mark(state, &path, HISTORY.claimed, rule)?;
    Ok(Map::from_iter([("reward".into(), items)]))
}

fn grant_unique(state: &mut PlayerState, event: Event<'_>) -> RuleResult<Value> {
    let Event { package, id, .. } = event;
    let config = require_dyn_act_config(package, id)?;
    let rows = config
        .field_array("itemList").filter(|rows| !rows.is_empty()).or_internal("唯一登录缺少奖励配置")?;
    let rewards = rows.iter().map(|row| json_reward(package, &row["rewardItem"]))
        .collect::<RuleResult<Vec<_>>>()?;
    let rewards = rewards.into_iter().zip(rows)
        .filter_map(|(reward, row)| {
            let check = row["needStorageCheck"].as_bool().unwrap_or_default();
            (!check || !has_reward_item(state, &reward)).then_some(reward)
        })
        .collect::<Vec<_>>();
    event.grant_login(state, &rewards, None)
}
