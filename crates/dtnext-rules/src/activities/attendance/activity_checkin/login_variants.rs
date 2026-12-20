use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use super::{
    active_end, activity_state, activity_window, game_day_key,
    json_rewards, orundum_receipt, require_dyn_act_config, require_type,
    response_field, write_activity,
};
use crate::grant::{grant_activity_rewards, grant_rewards_with_chars};
use crate::{RuleError, random};

const PRAY: &str = "PRAY_ONLY";
const UNIQUE: &str = "UNIQUE_ONLY";
const PRAY_DAYS: i64 = 14;
const PRAY_DAILY: usize = 2;
const PRAY_BONUS_THRESHOLD: i64 = 400;
// 公告公开了奖额档位，内容包只配置签位数和展示文案。各档暂按等概率抽取。
const PRAY_AMOUNTS: [i64; 6] = [200, 300, 400, 500, 600, 800];

fn pray_counter(activity: &Map<String, Value>, key: &str, initial: i64) -> Result<i64, RuleError> {
    match activity.get(key) {
        None => Ok(initial),
        Some(value) => value
            .as_i64()
            .filter(|value| *value >= initial)
            .ok_or_else(|| RuleError::internal(format!("祈愿状态 {key} 无效"))),
    }
}

fn pray_state(
    state: &mut PlayerState,
    activity_id: &str,
    now: i64,
) -> Result<Map<String, Value>, RuleError> {
    let mut activity = activity_state(state, PRAY, activity_id)?;
    let last_ts = pray_counter(&activity, "lastTs", -1)?;
    if last_ts > now {
        return Err(RuleError::bad_request("当前时间早于上次祈愿"));
    }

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

fn pray_window(package: &Package, activity_id: &str, now: i64) -> Result<(), RuleError> {
    let (start, _) = activity_window(package, activity_id, now)?;
    let end = active_end(package, activity_id)
        .filter(|end| *end >= start)
        .ok_or_else(|| RuleError::internal("祈愿活动缺少有效结束时间"))?;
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
) -> Result<(), RuleError> {
    pray_window(package, activity_id, now)?;
    let activity = pray_state(state, activity_id, now)?;
    write_activity(state, PRAY, activity_id, activity)
}

fn pray_choices(
    choices: Option<&[Option<i64>]>,
    daily: usize,
    slot_count: i64,
) -> Result<Vec<i64>, RuleError> {
    let choices = choices
        .filter(|choices| choices.len() == daily)
        .ok_or_else(|| RuleError::bad_request("prayArray 必须用尽当日选签次数"))?;
    let mut indices = Vec::with_capacity(daily);
    for choice in choices {
        let index = choice
            .filter(|index| (0..slot_count).contains(index) && !indices.contains(index))
            .ok_or_else(|| RuleError::bad_request("prayArray 必须使用互不重复的有效零基索引"))?;
        indices.push(index);
    }
    Ok(indices)
}

pub(super) fn pray_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    pray_array: Option<&[Option<i64>]>,
    mut seed: u64,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, PRAY)?;
    pray_window(package, activity_id, now)?;
    let config = require_dyn_act_config(package, activity_id)?;
    let slot_count = config
        .get("slotCount")
        .and_then(Value::as_i64)
        .or_else(|| config.get("poolCount").and_then(Value::as_i64))
        .filter(|count| *count > PRAY_DAILY as i64)
        .ok_or_else(|| RuleError::internal("祈愿配置缺少有效签位数"))?;
    let mut activity = pray_state(state, activity_id, now)?;
    let daily = activity["prayDaily"]
        .as_u64()
        .filter(|daily| (PRAY_DAILY as u64..=PRAY_DAILY as u64 + 1).contains(daily))
        .ok_or_else(|| RuleError::internal("祈愿当日选签次数无效"))? as usize;
    let choices = pray_choices(pray_array, daily, slot_count)?;
    if activity["praying"].as_i64() == Some(1) || activity["praying"].as_bool() == Some(true) {
        let count = activity["prayMax"]
            .as_i64()
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::internal("已领取祈愿缺少奖励数量"))?;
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

    let items = grant_activity_rewards(
        state,
        package,
        now,
        activity_id,
        &[RewardBundle::new("4003", best_amount, "DIAMOND_SHD")],
        None,
    )?;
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
) -> Result<(), RuleError> {
    activity_window(package, activity_id, now)?;
    let path = ["activity", UNIQUE, activity_id, "reward"];
    if !state.contains(&path) {
        state.set_i64(&path, 1)?;
    }
    Ok(())
}

fn has_reward_item(state: &mut PlayerState, reward: &RewardBundle) -> bool {
    let id = reward.id.as_str();
    let item_type = reward.item_type.as_str();
    if let Some(field) = dtnext_rules_core::item::status_field(item_type) {
        return state.get_i64(&["status", field]).unwrap_or(0) > 0;
    }
    match item_type {
        "CHAR" => dtnext_rules_core::special_operator::owned_instance(state, id).is_some(),
        "FURN" => {
            state
                .get_i64(&["building", "furniture", id, "count"])
                .unwrap_or(0)
                > 0
        }
        "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", id]).unwrap_or(0) > 0,
        "PLAYER_AVATAR" => state.contains(&["avatar", "avatar_icon", id]),
        "MAGAZINE_LEAF" => state.contains(&["gallery", "leafMap", id]),
        "STICKER" => state.contains(&["gallery", "stickerMap", id]),
        _ if dtnext_rules_core::item::is_consumable_type(item_type) => state
            .object_keys(&["consumable", id])
            .unwrap_or_default()
            .iter()
            .any(|inst| {
                state
                    .get_i64(&["consumable", id, inst, "count"])
                    .unwrap_or(0)
                    > 0
            }),
        _ => state.inventory_count(id) > 0,
    }
}

pub(super) fn unique_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, UNIQUE)?;
    activity_window(package, activity_id, now)?;
    let path = ["activity", UNIQUE, activity_id, "reward"];
    if let Some(marker) = state.get(&path) {
        let marker = marker
            .as_i64()
            .ok_or_else(|| RuleError::internal("唯一登录奖励领取标记无效"))?;
        if marker == 0 {
            return Ok(response_field("reward", &[]));
        }
    }
    let config = require_dyn_act_config(package, activity_id)?;
    let rows = config
        .get("itemList")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| RuleError::internal("唯一登录缺少奖励配置"))?;
    let configured_items = rows
        .iter()
        .map(|row| row.get("rewardItem").cloned().unwrap_or(Value::Null))
        .collect::<Vec<_>>();
    let rewards = json_rewards(package, &Value::Array(configured_items))?;
    let rewards = rewards
        .into_iter()
        .zip(rows)
        .filter_map(|(reward, row)| {
            let need_storage_check = row["needStorageCheck"].as_bool().unwrap_or(false);
            (!need_storage_check || !has_reward_item(state, &reward)).then_some(reward)
        })
        .collect::<Vec<_>>();
    let mut items = Vec::new();
    for reward in &rewards {
        let batch = std::slice::from_ref(reward);
        match reward.item_type.as_str() {
            "CHAR" => {
                items.extend(grant_rewards_with_chars(state, package, now, batch)?.reward_items)
            }
            "ITEM_PACK" | "MAGAZINE_LEAF" | "STICKER" => {
                let granted = crate::grant::gallery::grant_bundles(state, package, now, batch)?;
                items.extend(granted.iter().map(|item| item.to_json()));
            }
            _ => {
                let granted =
                    grant_activity_rewards(state, package, now, activity_id, batch, None)?;
                items.extend(granted.iter().map(|item| item.to_json()));
            }
        }
    }
    state.set_i64(&path, 0)?;
    Ok(Map::from_iter([("reward".into(), Value::Array(items))]))
}
