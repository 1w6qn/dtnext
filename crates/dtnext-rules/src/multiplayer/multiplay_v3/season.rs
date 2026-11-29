use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::content::{self, Season, ACTIVITY_TYPE};
use crate::RuleError;

pub(super) fn check_entry(state: &mut PlayerState) -> Result<(), RuleError> {
    if !entry_unlocked(state) {
        return Err(RuleError::bad_request("促融共竞需要通关主线 3-8"));
    }
    Ok(())
}

fn entry_unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", crate::team_quest::MAIN_ENTRY, "state"])
        .is_some_and(|value| value >= 2)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !entry_unlocked(state) {
        return Ok(());
    }
    for id in content::rewarding_seasons(package, now) {
        let season = content::load(package, id)?;
        ensure(state, &season)?;
        refresh_daily(state, &season, now)?;
        let coin = super::buff_coin(state, &season);
        super::notify_unlocks(state, &season, now, None, coin)?;
    }
    Ok(())
}

pub(super) fn ensure(state: &mut PlayerState, season: &Season) -> Result<(), RuleError> {
    let path = ["activity", ACTIVITY_TYPE, season.id.as_str()];
    let defaults = default_state(season)?;
    match state.get(&path) {
        None | Some(Value::Null) => {
            state.set_value(&path, defaults)?;
            Ok(())
        }
        Some(Value::Object(current)) => update_missing(state, &path, &current, defaults),
        _ => Err(RuleError::internal("共竞赛季存档格式无效")),
    }
}

fn update_missing(
    state: &mut PlayerState,
    path: &[&str],
    current: &Map<String, Value>,
    defaults: Value,
) -> Result<(), RuleError> {
    let Value::Object(defaults) = defaults else {
        return Ok(());
    };
    for (key, default) in defaults {
        let mut child = path.to_vec();
        child.push(&key);
        match current.get(&key) {
            None | Some(Value::Null) => {
                state.set_value(&child, default)?;
            }
            Some(Value::Object(value)) if default.is_object() => {
                update_missing(state, &child, value, default)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn default_state(season: &Season) -> Result<Value, RuleError> {
    let basic_buff = season.data["SquadEffectList"]
        .as_array()
        .into_iter()
        .flatten()
        .min_by_key(|effect| effect["SortId"].as_i64().unwrap_or(i64::MAX))
        .and_then(|effect| effect["Id"].as_str())
        .ok_or_else(|| RuleError::internal("缺少共竞初始比赛风格"))?;
    let titles = season.data["ConstData"]["TrainPartnerTitleList"]
        .as_array()
        .filter(|titles| {
            titles.len() == 2
                && titles.iter().all(|title| {
                    title
                        .as_str()
                        .is_some_and(|id| season.data["TitleDataDict"].get(id).is_some())
                })
        })
        .ok_or_else(|| RuleError::internal("缺少共竞初始称号"))?;
    let templates: Map<String, Value> = season.data["PhotoTypeDataDict"]
        .as_object()
        .into_iter()
        .flat_map(Map::keys)
        .map(|key| (key.clone(), json!({})))
        .collect();
    let photo_slots: Map<String, Value> = templates
        .keys()
        .map(|key| (key.clone(), json!("")))
        .collect();
    let albums: Map<String, Value> = season.data["PhotoWeeklyRewardDataDict"]
        .as_object()
        .into_iter()
        .flat_map(Map::keys)
        .map(|key| (key.clone(), json!({ "commit": false, "slot": photo_slots })))
        .collect();
    let squads: Map<String, Value> = season.data["SquadInfoList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| {
            let mode = record["ModeType"].as_str()?;
            Some((
                mode.to_owned(),
                json!({"prefer": [], "backup": [], "buffId": basic_buff}),
            ))
        })
        .collect();
    Ok(json!({
        "globalBan": false,
        "collection": {
            "info": {"finishCnt": 0, "mentorCnt": 0, "likeCnt": 0},
            "title": {"unlock": titles, "select": titles},
            "photo": {"template": templates, "album": albums},
        },
        "milestone": {"point": 0, "got": []},
        "daily": {"process": 0, "state": 0},
        "troop": {
            "buff": {"unlock": [basic_buff], "coin": 0, "star": 0},
            "squads": squads,
        },
        "stage": {},
        "match": {"bannedUntilTs": 0, "lastModeList": [], "lastMentorType": 0, "lastReverse": 0},
        "team": {},
        "scene": {},
    }))
}

pub(super) fn refresh_daily(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
) -> Result<(), RuleError> {
    let id = season.id.as_str();
    let day = crate::open_server::day_key(now);
    let path = ["dnExt", "multiplayV3", id, "dailyDay"];
    match state.get_i64(&path) {
        Some(previous) if previous >= day => return Ok(()),
        // 首次接管导入档时保留原有每日进度，之后按业务日清空。
        Some(_) => {
            state.set_value(
                &["activity", ACTIVITY_TYPE, id, "daily"],
                json!({"process": 0, "state": 0}),
            )?;
        }
        None => {}
    }
    state.set_i64(&path, day)?;
    Ok(())
}
