//! 好友排序的活动公开投影；只读取被查询玩家，不暴露私有活动子树。

use dtnext_data::Package;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

/// 仅接受模板中的单个标识符，不解释路径、转义或通配符。
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// 官方 TeamQuest Lua 按 team.member 数组长度判断组队，仅组队中读取 leaveTs。
fn team_quest_public(activity: &Value) -> Option<Value> {
    let activity = activity.as_object()?;
    let team = match activity.get("team") {
        None | Some(Value::Null) => return Some(json!({ "inTeam": false, "leaveTs": 0 })),
        Some(Value::Object(team)) => team,
        Some(_) => return None,
    };
    let in_team = match team.get("member") {
        None | Some(Value::Null) => false,
        Some(Value::Array(members)) => members.len() > 1,
        Some(_) => return None,
    };
    let leave_ts = if in_team {
        match team.get("leaveTs") {
            None | Some(Value::Null) => 0,
            Some(value) => value.as_i64()?,
        }
    } else {
        0
    };
    Some(json!({ "inTeam": in_team, "leaveTs": leave_ts }))
}

/// 按 activity.{type}.{id} 查询键生成响应中的 activity 对象。
///
/// 校验检索键和内容包中的活动类型，实时活动优先读取小队记录。
pub fn social_sort_activity(
    state: &mut PlayerState,
    package: &Package,
    sort_keys: &[String],
    mut current: impl FnMut(&mut PlayerState, &str, &str) -> Option<Value>,
) -> Value {
    let mut activities = Map::new();
    for key in sort_keys {
        let mut parts = key.split('.');
        let (Some("activity"), Some(activity_type), Some(activity_id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !matches!(activity_type, "TEAM_QUEST" | "AUTOCHESS_SEASON")
            || !identifier(activity_id)
        {
            continue;
        }
        if activity_type == "AUTOCHESS_SEASON" && dtnext_rules_core::activity::is_legacy_autochess(activity_id) {
            if let Some(public) = current(state, activity_type, activity_id) {
                insert(&mut activities, activity_type, activity_id, public);
            }
            continue;
        }
        // BasicInfo 索引已指向字典 Value 的 BasicData，不再把记录当 Key/Value wrapper。
        let Some(basic) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id) else {
            continue;
        };
        if basic.str("Id") != Some(activity_id)
            || basic
                .i64("Type")
                .and_then(|value| package.enum_name("enum__Torappu_ActivityType", value))
                != Some(activity_type)
        {
            continue;
        }
        if activity_type != "TEAM_QUEST" {
            continue;
        }
        let public = current(state, activity_type, activity_id).or_else(|| {
            state
                .get(&["activity", activity_type, activity_id])
                .as_ref()
                .and_then(team_quest_public)
        });
        let Some(public) = public else {
            continue;
        };
        insert(&mut activities, activity_type, activity_id, public);
    }
    Value::Object(activities)
}

fn insert(activities: &mut Map<String, Value>, activity_type: &str, activity_id: &str, public: Value) {
    let family = activities.entry(activity_type.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(entries) = family.as_object_mut() {
        entries.insert(activity_id.to_string(), public);
    }
}

pub fn battle_presence(expire: Option<i64>) -> Value {
    json!({ "inBattle": expire.is_some(), "battleExpire": expire.unwrap_or(0) })
}
