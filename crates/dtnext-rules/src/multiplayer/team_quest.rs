//! 共竞目标的内容、玩家任务、积分里程碑和客户端投影。

pub mod progress;
pub mod teams;

use std::collections::BTreeSet;

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::dyn_act::require_dyn_act_config;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::ext::{ext_get, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::{GrantedItem, RuleError};

const FAMILY: &str = "TEAM_QUEST";
pub const MAIN_ENTRY: &str = "main_03-08";
const COOP_GOALS: [[i64; 3]; 9] = [
    [5, 10, 20],     // 通关，排除训练赛
    [10, 20, 40],    // 嘉奖印章
    [150, 300, 500], // 击败敌人
    [5, 10, 20],     // 障碍漂航飞翼
    [5, 10, 20],     // 堡垒守御波次
    [3, 5, 10],      // 互选模式
    [10, 20, 40],    // 称号
    [5, 10, 20],     // 选手影集
    [5, 10, 20],     // 送出点赞
];

pub struct Content {
    pub id: String,
    pub target_id: String,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub capacity: usize,
    entry_stage: &'static str,
    point_item: String,
    missions: Vec<Mission>,
    milestones: Vec<Milestone>,
    share_ids: Vec<String>,
}

struct Mission {
    id: String,
    metric: usize,
    goal: i64,
    normal_reward: i64,
    team_reward: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DynActivity {
    const_data: Constants,
    mission_list: Vec<MissionRow>,
    milestone_list: Vec<Milestone>,
    share_info_data: Vec<ShareRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Constants {
    target_id: String,
    team_slot_cnt: usize,
    milestone_item_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MissionRow {
    id: String,
    sort_id: usize,
    normal_reward_cnt: i64,
    team_reward_cnt: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Milestone {
    id: String,
    level: i64,
    need_point_cnt: i64,
    reward_item: RewardBundle,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShareRow {
    share_id: String,
    share_data_order: usize,
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
}

fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let info = package.record(TABLE, "BasicInfo", id)?;
    (info.str("Id") == Some(id)
        && package.enum_name("enum__Torappu_ActivityType", info.i64("Type")?) == Some(FAMILY))
    .then_some(info)
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    basic(package, id).is_some()
}

pub fn activity_ids(package: &Package) -> Vec<String> {
    let mut ids = package.keys(TABLE, "BasicInfo").unwrap_or_default();
    ids.retain(|id| is_activity(package, id));
    ids.sort();
    ids
}

pub fn load(package: &Package, id: &str) -> Result<Content, RuleError> {
    let info = basic(package, id).ok_or_else(|| RuleError::bad_request("共竞目标活动不存在"))?;
    let invalid = || RuleError::internal(format!("共竞目标 {id} 内容配置无效"));
    let start = info.i64("StartTime").ok_or_else(invalid)?;
    let end = info.i64("EndTime").ok_or_else(invalid)?;
    let reward_end = info.i64("RewardEndTime").ok_or_else(invalid)?;
    if start <= 0 || start > end || end > reward_end {
        return Err(invalid());
    }
    let mut data: DynActivity = serde_json::from_value(require_dyn_act_config(package, id)?)
        .map_err(|error| RuleError::internal(format!("共竞目标 {id} 配置解码失败：{error}")))?;
    let constants = data.const_data;
    // DynActs 只给奖励和展示文本。达成条件依据《共竞目标限时任务》首期任务表绑定。
    if id != "act1teamquest"
        || constants.target_id != "act2multi"
        || constants.milestone_item_id.is_empty()
        || constants.team_slot_cnt < 2
        || data.mission_list.len() != COOP_GOALS.len() * 3
        || data.milestone_list.is_empty()
        || data.share_info_data.len() != 6
    {
        return Err(invalid());
    }
    data.mission_list.sort_by_key(|row| row.sort_id);
    let mut missions = Vec::with_capacity(data.mission_list.len());
    for (index, row) in data.mission_list.into_iter().enumerate() {
        if row.sort_id != index + 1
            || row.id != format!("1teamquest_{}", row.sort_id)
            || row.normal_reward_cnt <= 0
            || row.team_reward_cnt < 0
        {
            return Err(invalid());
        }
        let metric = index / 3;
        missions.push(Mission {
            id: row.id,
            metric,
            goal: COOP_GOALS[metric][index % 3],
            normal_reward: row.normal_reward_cnt,
            team_reward: row.team_reward_cnt,
        });
    }
    data.milestone_list.sort_by_key(|row| row.level);
    let mut milestone_ids = BTreeSet::new();
    for row in &data.milestone_list {
        if row.id.is_empty()
            || !milestone_ids.insert(row.id.as_str())
            || row.need_point_cnt <= 0
            || row.reward_item.id.is_empty()
            || row.reward_item.count <= 0
            || row.reward_item.item_type.is_empty()
        {
            return Err(invalid());
        }
    }
    data.share_info_data.sort_by_key(|row| row.share_data_order);
    let mut share_ids = Vec::with_capacity(data.share_info_data.len());
    for (index, row) in data.share_info_data.into_iter().enumerate() {
        if row.share_data_order != index + 1 || row.share_id != format!("showData_{}", index + 1) {
            return Err(invalid());
        }
        share_ids.push(row.share_id);
    }
    Ok(Content {
        id: id.to_owned(),
        target_id: constants.target_id,
        start,
        end,
        reward_end,
        capacity: constants.team_slot_cnt,
        entry_stage: MAIN_ENTRY,
        point_item: constants.milestone_item_id,
        missions,
        milestones: data.milestone_list,
        share_ids,
    })
}

pub fn eligible(state: &mut PlayerState, content: &Content) -> bool {
    state
        .get_i64(&["dungeon", "stages", content.entry_stage, "state"])
        .is_some_and(|rank| rank >= 2)
}

fn root(id: &str) -> [&str; 3] {
    ["activity", FAMILY, id]
}

fn object(value: &mut Value) -> Result<&mut Map<String, Value>, RuleError> {
    if value.is_null() {
        *value = json!({});
    }
    value
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("共竞目标存档结构无效"))
}

fn subobject<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, RuleError> {
    object(map.entry(key).or_insert(Value::Null))
}

fn members(team: &Value) -> &[Value] {
    team["member"].as_array().map_or(&[], Vec::as_slice)
}

fn claimed(mission: &Value) -> bool {
    mission["state"].as_i64() == Some(1)
}

/// 只从单人队伍的旧投影提取个人数据。首次投影后固定该基数。
pub fn imported_stats(state: &mut PlayerState, content: &Content) -> ([i64; 9], [i64; 6]) {
    if let Some(saved) = ext_get(state, &["teamQuest", &content.id, "importedStats"]) {
        return serde_json::from_value(saved).unwrap_or_default();
    }
    let mut stats: [i64; 9] = [0; 9];
    let mut share = [0; 6];
    let Some(activity) = state.get(&root(&content.id)) else {
        return (stats, share);
    };
    let team = members(&activity["team"]);
    if team.len() != 1 || !team[0].is_string() {
        return (stats, share);
    }
    for mission in &content.missions {
        let old = &activity["mission"]["missions"][&mission.id];
        if !claimed(old) {
            stats[mission.metric] =
                stats[mission.metric].max(old["progress"][0].as_i64().unwrap_or(0));
        }
    }
    for (index, key) in content.share_ids.iter().enumerate() {
        share[index] = activity["share"]["showData"][key]
            .as_i64()
            .unwrap_or(0)
            .max(0);
    }
    (stats, share)
}

pub fn project(
    state: &mut PlayerState,
    content: &Content,
    team: Value,
    stats: [i64; 9],
    share: [i64; 6],
) -> Result<(), RuleError> {
    let path = root(&content.id);
    let mut data = state.get(&path).unwrap_or(Value::Null);
    let activity = object(&mut data)?;
    activity.insert("team".into(), team);

    let missions = subobject(subobject(activity, "mission")?, "missions")?;
    for mission in &content.missions {
        let row = missions.entry(&mission.id).or_insert(Value::Null);
        let complete = claimed(row);
        let progress = if complete {
            mission.goal
        } else {
            stats[mission.metric].clamp(0, mission.goal)
        };
        let row = object(row)?;
        row.insert("state".into(), json!(i64::from(complete)));
        row.insert("progress".into(), json!([progress, mission.goal]));
    }

    let milestone = subobject(activity, "milestone")?;
    let point = milestone.entry("point").or_insert(Value::Null);
    if point.is_null() {
        *point = json!(0);
    }
    let got = milestone.entry("got").or_insert(Value::Null);
    if got.is_null() {
        *got = json!([]);
    }
    let show_data = subobject(subobject(activity, "share")?, "showData")?;
    show_data.retain(|id, _| content.share_ids.contains(id));
    for (index, key) in content.share_ids.iter().enumerate() {
        show_data.insert(key.clone(), json!(share[index].max(0)));
    }

    let imported_path = ["teamQuest", &content.id, "importedStats"];
    if ext_get(state, &imported_path).is_none() {
        let imported = imported_stats(state, content);
        ext_set(state, &imported_path, json!(imported))?;
    }
    state.set_value(&path, data)?;
    Ok(())
}

pub fn confirm(
    state: &mut PlayerState,
    content: &Content,
    mission_ids: &[String],
) -> Result<Vec<Value>, RuleError> {
    let requested: BTreeSet<&str> = mission_ids.iter().map(String::as_str).collect();
    if requested.is_empty() || requested.len() > content.missions.len() || !eligible(state, content)
    {
        return Err(RuleError::bad_request("共竞目标任务不可领取"));
    }
    let path = root(&content.id);
    let mut data = state
        .get(&path)
        .ok_or_else(|| RuleError::bad_request("共竞目标尚未同步"))?;
    let teamed = members(&data["team"]).len() > 1;
    let activity = object(&mut data)?;
    let missions = subobject(subobject(activity, "mission")?, "missions")?;
    let mut count = 0_i64;
    for id in requested {
        let mission = content
            .missions
            .iter()
            .find(|mission| mission.id == id)
            .ok_or_else(|| RuleError::bad_request("共竞目标任务不存在"))?;
        let row = missions
            .get_mut(id)
            .ok_or_else(|| RuleError::bad_request("共竞目标任务尚未同步"))?;
        if claimed(row) {
            continue;
        }
        if row["progress"][0].as_i64().unwrap_or(0) < mission.goal {
            return Err(RuleError::bad_request("共竞目标任务尚未达成"));
        }
        let bonus = if teamed { mission.team_reward } else { 0 };
        count = count.saturating_add(mission.normal_reward.saturating_add(bonus));
        object(row)?.insert("state".into(), json!(1));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let milestone = subobject(activity, "milestone")?;
    let prior = milestone.get("point").and_then(Value::as_i64).unwrap_or(0);
    milestone.insert("point".into(), json!(prior.max(0).saturating_add(count)));
    state.set_value(&path, data)?;
    Ok(vec![
        GrantedItem {
            id: content.point_item.clone(),
            count,
            ty: "ACTIVITY_ITEM".into(),
        }
        .to_json(),
    ])
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    content: &Content,
    milestone_id: Option<&str>,
    now: i64,
) -> Result<Claim, RuleError> {
    if !(content.start..=content.reward_end).contains(&now) || !eligible(state, content) {
        return Err(RuleError::bad_request("共竞目标里程碑未开放"));
    }
    let path = ["activity", FAMILY, &content.id, "milestone"];
    let mut value = state.get(&path).unwrap_or(Value::Null);
    let milestone = object(&mut value)?;
    let points = milestone.get("point").and_then(Value::as_i64).unwrap_or(0);
    if let Some(id) = milestone_id {
        if !content
            .milestones
            .iter()
            .any(|row| row.id == id && points >= row.need_point_cnt)
        {
            return Err(RuleError::bad_request("共竞目标里程碑不存在或积分不足"));
        }
    }
    let got = milestone.entry("got").or_insert(json!([]));
    let got = got
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("共竞目标里程碑领取记录无效"))?;
    let mut milestones = Vec::new();
    let mut rewards = Vec::new();
    for row in &content.milestones {
        if row.need_point_cnt <= points
            && milestone_id.is_none_or(|id| row.id == id)
            && !got.iter().any(|value| value.as_str() == Some(&row.id))
        {
            got.push(json!(row.id));
            rewards.push(row.reward_item.clone());
            milestones.push(row.id.clone());
        }
    }
    let items = if rewards.is_empty() {
        Vec::new()
    } else {
        let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
        state.set_value(&path, value)?;
        items
    };
    Ok(Claim { milestones, items })
}
