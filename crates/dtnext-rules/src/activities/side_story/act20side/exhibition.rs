use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use rand::{rngs::StdRng, seq::SliceRandom, Rng};
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::activities::missions::{record_act20side, Act20sideEvent};
use crate::activities::shared::rewards::ActivityRewards;
use crate::{RewardBundle, RuleError};

use super::{
    content, empty_car, installed, items_response, owned, require_workshop, validate_car, EXT,
    PART, SLOTS, TYPE,
};

pub(super) const DAILY_VOTES: usize = 3;
pub(crate) const VOTE_EVENT_KIND: &str = "act20sideVote";

fn has_joined(state: &mut PlayerState, id: &str) -> bool {
    state
        .get(&["activity", TYPE, id, "hasJoinedExhibition"])
        .is_some_and(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
}

pub fn exhibition_profile(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    id: &str,
    now: i64,
) -> Option<Value> {
    if !content::edition_open(package, id, now, false) || !has_joined(state, id) {
        return None;
    }
    let car = state.get(&["car", "exhibitionCar"])?;
    let car = validate_car(state, package, &car).ok()?;
    let mut profile = crate::social_profile::social_profile(state, uid);
    let card = profile.as_object_mut()?;
    card.retain(|key, _| {
        matches!(
            key.as_str(),
            "nickName"
                | "uid"
                | "serverName"
                | "nickNumber"
                | "level"
                | "lastOnlineTime"
                | "recentVisited"
                | "avatar"
                | "secretary"
                | "secretarySkinId"
                | "secretarySkinSp"
                | "assistCharList"
        )
    });
    let assist_slot = card
        .get("assistCharList")
        .and_then(Value::as_array)
        .map_or(0, |agents| {
            agents
                .iter()
                .position(|agent| !agent.is_null())
                .unwrap_or(agents.len())
        });
    card.insert("assistSlotIndex".to_owned(), json!(assist_slot));
    Some(
        json!({"isNpc": false, "npcId": null, "npcName": null, "businessCard": profile, "car": car}),
    )
}

pub fn receive_exhibition_vote(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    voted_at: i64,
) -> Result<(), RuleError> {
    if !content::edition_open(package, id, voted_at, false) || !has_joined(state, id) {
        return Ok(());
    }
    refresh_day(state, id, now)?;
    let voted_day = crate::reset::latest_game_day_start(voted_at);
    let today = ext_get_i64(state, &[EXT, id, "judgeDay"]);
    increment_hot_value(state, id, "hotVal")?;
    if today == Some(voted_day) {
        increment_hot_value(state, id, "dailyHotVal")?;
    }
    Ok(())
}

fn increment_hot_value(state: &mut PlayerState, id: &str, key: &str) -> Result<(), RuleError> {
    let path = ["activity", TYPE, id, "hotValue", key];
    let value = state.get_i64(&path).unwrap_or_default();
    state.set_i64(&path, value.saturating_add(1).clamp(0, i64::from(i32::MAX)))?;
    Ok(())
}

pub(super) fn refresh_day(state: &mut PlayerState, id: &str, now: i64) -> Result<(), RuleError> {
    let day = crate::reset::latest_game_day_start(now);
    let day_path = [EXT, id, "judgeDay"];
    let previous = ext_get_i64(state, &day_path);
    if previous.is_none_or(|old| old < day) {
        if previous.is_some() {
            state.set_i64(
                &["activity", TYPE, id, "dailyJudgeTimes"],
                DAILY_VOTES as i64,
            )?;
            state.set_i64(&["activity", TYPE, id, "hotValue", "dailyHotVal"], 0)?;
        }
        ext_remove(state, &[EXT, id, "versus"])?;
        ext_set_i64(state, &day_path, day)?;
    }
    Ok(())
}

fn current(state: &mut PlayerState, id: &str) -> usize {
    DAILY_VOTES
        - state
            .get_i64(&["activity", TYPE, id, "dailyJudgeTimes"])
            .unwrap_or(DAILY_VOTES as i64)
            .clamp(0, DAILY_VOTES as i64) as usize
}

pub(super) fn judge(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    rng: &mut StdRng,
    candidates: Vec<Value>,
) -> Result<Value, RuleError> {
    require_workshop(state, package, now, id, false)?;
    refresh_day(state, id, now)?;
    let current = current(state, id);
    let stored = [EXT, id, "versus"];
    let pairs = if let Some(pairs) = ext_get(state, &stored) {
        pairs
    } else {
        let detail = content::residents(package, id)
            .ok_or_else(|| RuleError::internal("缺少理想城居民配置"))?;
        let mut residents: Vec<_> = content::dict(detail, "ResidentCartDatas")
            .map(|(key, _)| key)
            .collect();
        let mut equipment: Vec<_> = content::equipment(package)
            .filter(|(_, row)| content::random_part(row))
            .collect();
        if residents.len() < DAILY_VOTES * 2 || equipment.is_empty() {
            return Err(RuleError::internal("自走车友会候选数据不足"));
        }
        residents.shuffle(rng);
        equipment.shuffle(rng);
        let mut pairs = Vec::with_capacity(DAILY_VOTES);
        for choices in residents[..DAILY_VOTES * 2].chunks_exact(2) {
            let pair: Vec<_> = choices.iter().map(|npc| {
                let mut car = empty_car();
                for slot in SLOTS {
                    let compatible: Vec<_> = equipment.iter()
                        .filter(|(_, row)| content::slots(row).any(|pos| pos == slot)).collect();
                    if !compatible.is_empty() {
                        let unseen: Vec<_> = compatible.iter().copied().filter(|(part, _)| owned(state, part) == 0).collect();
                        let pool = if unseen.is_empty() { &compatible } else { &unseen };
                        car[slot] = json!(pool[rng.gen_range(0..pool.len())].0);
                    }
                }
                json!({"isNpc": true, "npcId": npc, "npcName": "际崖城居民", "businessCard": null, "car": car})
            }).collect();
            pairs.push(pair);
        }
        // 保留一组居民。真实候选来自当前活动已发布的车辆，快照随本次评选持久化。
        let mut seen = BTreeSet::new();
        let mut candidates = candidates.into_iter().filter(|candidate| {
            real_candidate_uid(candidate).is_some_and(|uid| seen.insert(uid.to_owned()))
        });
        for pair in pairs.iter_mut().skip(1) {
            for entry in pair.iter_mut() {
                if let Some(candidate) = candidates.next() {
                    *entry = candidate;
                }
            }
            pair.shuffle(rng);
        }
        let pairs = json!(pairs);
        ext_set(state, &stored, pairs.clone())?;
        pairs
    };
    Ok(json!({"versus": {"versusInfo": pairs, "current": current}}))
}

pub(super) fn pick(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    picked: i64,
    rng: &mut StdRng,
    uid: &str,
) -> Result<Value, RuleError> {
    require_workshop(state, package, now, id, false)?;
    refresh_day(state, id, now)?;
    let current = current(state, id);
    if current >= DAILY_VOTES || !(0..=1).contains(&picked) {
        return Err(RuleError::bad_request("无效的自走车评选"));
    }
    let pairs = ext_get(state, &[EXT, id, "versus"])
        .ok_or_else(|| RuleError::bad_request("请先开始自走车评选"))?;
    let candidate = &pairs[current][picked as usize];
    if candidate.is_null() {
        return Err(RuleError::bad_request("自走车评选候选项不存在"));
    }
    let mut rewards = vec![RewardBundle::new("4001", 2_000, "GOLD")];
    if current == 0 || rng.gen_bool(0.5) {
        let mut parts = installed(&candidate["car"]);
        parts.sort_unstable();
        parts.dedup();
        if current == 0 {
            let unseen: Vec<_> = parts
                .iter()
                .filter(|id| owned(state, id) == 0)
                .cloned()
                .collect();
            if !unseen.is_empty() {
                parts = unseen;
            }
        }
        if !parts.is_empty() {
            rewards.push(RewardBundle::new(
                &parts[rng.gen_range(0..parts.len())],
                1,
                PART,
            ));
        }
    }
    let items = state.grant_rewards(package, now, &rewards)?;
    state.set_i64(
        &["activity", TYPE, id, "dailyJudgeTimes"],
        (DAILY_VOTES - current - 1) as i64,
    )?;
    record_act20side(state, package, now, id, Act20sideEvent::ApprovalCar)?;
    if let Some(target) = real_candidate_uid(candidate).filter(|target| *target != uid) {
        let day = crate::reset::latest_game_day_start(now);
        let event_id = format!("{VOTE_EVENT_KIND}:{}", json!([id, day, uid, target]));
        crate::social_events::queue(
            state,
            &event_id,
            target,
            VOTE_EVENT_KIND,
            now,
            json!({"activityId": id}),
        )?;
    }
    Ok(items_response(&items))
}

fn real_candidate_uid(candidate: &Value) -> Option<&str> {
    if candidate.get("isNpc").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    candidate
        .pointer("/businessCard/uid")
        .and_then(Value::as_str)
        .filter(|uid| !uid.is_empty())
}
