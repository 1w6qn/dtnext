use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::super::multiplay_battle::claimed_milestones;
use crate::{ext, grant::grant_rewards_with_chars, GrantedItem, RuleError};

use super::{
    EXT, ID, ROOT,
    content::{self, Content},
};

const POINT: [&str; 5] = [ROOT[0], ROOT[1], ROOT[2], "milestone", "point"];
const GOT: [&str; 5] = [ROOT[0], ROOT[1], ROOT[2], "milestone", "got"];
const DAILY: [&str; 4] = [ROOT[0], ROOT[1], ROOT[2], "dailyMission"];

pub(super) fn refresh_daily(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let key = [EXT, "dailyDay"];
    let day = crate::reset::game_day_key(now);
    match ext::ext_get_i64(state, &key) {
        Some(last) if last >= day => return Ok(()),
        Some(_) => {
            state.set_value(&DAILY, json!({"process": 0, "state": 0}))?;
        }
        // 导入档没有服务端日期，首次接管时沿用现有每日进度。
        None => {}
    }
    ext::ext_set_i64(state, &key, day)?;
    Ok(())
}

fn add_points(state: &mut PlayerState, data: &Content, points: i64) -> Result<i64, RuleError> {
    let old = state.get_i64(&POINT).unwrap_or(0).max(0);
    let cap = data
        .mile_stone_list
        .iter()
        .map(|entry| entry.need_point_cnt)
        .max()
        .unwrap_or(0);
    let point = old.saturating_add(points.max(0)).min(cap).max(old);
    if point > old {
        state.set_i64(&POINT, point)?;
    }
    Ok(point - old)
}

pub(crate) fn grant_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if reward.id != "act2vmulti_token_cap" || !super::is_activity(package, ID) {
        return Ok(None);
    }
    if !super::reward_open(package, now) || !super::entered(state) {
        return Ok(Some(Vec::new()));
    }
    let data = content::load()?;
    let count = add_points(state, data, reward.count)?;
    Ok(Some(if count > 0 {
        vec![GrantedItem {
            id: reward.id.clone(),
            ty: "ACTIVITY_ITEM".into(),
            count,
        }]
    } else {
        Vec::new()
    }))
}

#[derive(Default)]
pub(super) struct StageAward<'a> {
    pub reward: Option<&'a RewardBundle>,
    pub milestone_add: i64,
    pub complete_daily_mission: bool,
    pub has_daily_process: bool,
}

pub(super) fn stage_rewards<'a>(
    state: &mut PlayerState,
    data: &'a Content,
    stage: &str,
    stars: i64,
    random_stage: bool,
    gave_up: bool,
) -> Result<StageAward<'a>, RuleError> {
    let state_path = [DAILY[0], DAILY[1], DAILY[2], DAILY[3], "state"];
    let daily = random_stage && !gave_up && state.get_i64(&state_path).unwrap_or(0) == 0;
    let mut award = StageAward {
        has_daily_process: daily && stars > 0,
        ..StageAward::default()
    };
    let Some(reward) = data.stage_star_reward_datas.get(stage).and_then(|table| {
        table.star_reward_datas.iter().find(|row| row.star_num == stars)
    }) else {
        return Ok(award);
    };
    let constants = &data.const_data;
    award.reward = reward.rewards.iter()
        .find(|item| item.id == constants.milestone_id && item.count > 0);
    if gave_up {
        return Ok(award);
    }
    let mut points = reward
        .rewards
        .iter()
        .filter(|item| item.id == constants.milestone_id)
        .map(|item| item.count)
        .sum::<i64>();
    if daily && reward.daily_mission_point > 0 {
        let process_path = [DAILY[0], DAILY[1], DAILY[2], DAILY[3], "process"];
        let progress = state
            .get_i64(&process_path)
            .unwrap_or(0)
            .saturating_add(reward.daily_mission_point)
            .min(constants.daily_mission_param);
        state.set_i64(&process_path, progress)?;
        if progress >= constants.daily_mission_param {
            award.complete_daily_mission = true;
            points = points.saturating_add(constants.daily_mission_reward_item.count);
            state.set_i64(&state_path, 1)?;
        }
    }
    award.milestone_add = add_points(state, data, points)?;
    Ok(award)
}

pub(super) struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    now: i64,
    id: Option<&str>,
) -> Result<Claim, RuleError> {
    let point = state.get_i64(&POINT).unwrap_or(0);
    let mut got = claimed_milestones(state, &GOT)?;
    let known: BTreeSet<_> = got.iter().map(String::as_str).collect();
    let rows: Vec<_> = data
        .mile_stone_list
        .iter()
        .filter(|row| {
            row.need_point_cnt <= point
                && id.is_none_or(|id| row.mile_stone_id == id)
                && !known.contains(row.mile_stone_id.as_str())
        })
        .collect();
    let milestones: Vec<_> = rows.iter().map(|row| row.mile_stone_id.clone()).collect();
    if milestones.is_empty() {
        return Ok(Claim {
            milestones,
            items: Vec::new(),
        });
    }
    let mut items = Vec::new();
    for reward in rows.into_iter().map(|row| &row.reward_item) {
        if reward.item_type == "NAME_CARD_SKIN" {
            let id = reward.id.as_str();
            state.set_value(&["nameCardStyle", "skin", "state", id, "unlock"], json!(true))?;
            let progress = ["nameCardStyle", "skin", "state", id, "progress"];
            if !state.contains(&progress) {
                state.set_value(&progress, Value::Null)?;
            }
            items.push(
                json!({"id":reward.id,"count":reward.count,"type":reward.item_type,"charGet":null}),
            );
        } else {
            items.extend(
                grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?
                    .reward_items,
            );
        }
    }
    got.extend_from_slice(&milestones);
    state.set_value(&GOT, json!(got))?;
    Ok(Claim { milestones, items })
}
