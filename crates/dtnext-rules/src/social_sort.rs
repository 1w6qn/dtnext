//! 好友排序的活动公开投影；只读取被查询玩家，不暴露私有活动子树。
//!
//! 当前仅有 TEAM_QUEST 的 inTeam/leaveTs 有可用状态依据。其它邀请插件需要的
//! inBattle/battleExpire 缺权威房间状态来源，因此忽略，不以缺失状态伪造 false/0。

use dtnext_data::Package;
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
/// type 使用官方枚举名称；同时核对内容包 BasicInfo 的真实活动 id/type 与玩家已存在
/// 的活动对象。未知族、非法键及没有可证状态的活动均忽略；不在读取时创建状态。
pub fn social_sort_activity(
    state: &mut PlayerState,
    package: &Package,
    sort_keys: &[String],
) -> Value {
    let mut activities = Map::new();
    for key in sort_keys {
        let mut parts = key.split('.');
        let (Some("activity"), Some(activity_type), Some(activity_id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if activity_type != "TEAM_QUEST"
            || !identifier(activity_type)
            || !identifier(activity_id)
        {
            continue;
        }
        // BasicInfo 索引已指向字典 Value 的 BasicData，不再把记录当 Key/Value wrapper。
        let Some(basic) = package.record("activity_table", "BasicInfo", activity_id) else {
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
        let Some(activity) = state.get(&["activity", activity_type, activity_id]) else {
            continue;
        };
        let Some(public) = team_quest_public(&activity) else {
            continue;
        };
        let family = activities
            .entry(activity_type.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(entries) = family.as_object_mut() {
            entries.insert(activity_id.to_string(), public);
        }
    }
    Value::Object(activities)
}
