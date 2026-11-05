//! 好友名片（FriendDataWithNameCard）投影：从玩家状态拼出社交端点返回的资料对象。
//!
//! 对齐参考实现 player-data-manager.ts 的 get socialInfo()：只读取状态、不写。
//! 字段缺失一律给协议默认值（全新号 / 精简存档），避免好友列表因空字段崩溃。

use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

/// 拼一个好友名片（uid 用请求方指定的账号 id，而不是存档里的 status.uid）。
pub fn social_profile(state: &mut PlayerState, uid: &str) -> Value {
    let nick_name = text(state, &["status", "nickName"]);
    let nick_number = number_text(state, &["status", "nickNumber"]);
    let level = int(state, &["status", "level"]);
    let register_ts = int(state, &["status", "registerTs"]);
    let main_stage_progress = state
        .get(&["status", "mainStageProgress"])
        .unwrap_or(Value::Null);
    let secretary = text(state, &["status", "secretary"]);
    let secretary_skin = text(state, &["status", "secretarySkinId"]);
    let resume = text(state, &["status", "resume"]);
    let server_name = text(state, &["status", "serverName"]);
    let avatar = state.get(&["status", "avatar"]).unwrap_or(Value::Null);
    let birthday = state
        .get(&["status", "birthday"])
        .unwrap_or_else(|| json!({ "month": 0, "day": 0 }));
    let last_online = int(state, &["status", "lastOnlineTs"]);
    let char_cnt = int(state, &["troop", "curCharInstId"]).max(1) - 1;
    let furn_cnt = state
        .object_keys(&["building", "furniture"])
        .map(|keys| keys.len() as i64)
        .unwrap_or(0);
    let skin_cnt = state
        .object_keys(&["skin", "characterSkins"])
        .map(|keys| keys.len() as i64)
        .unwrap_or(0);
    let assist_char_list = assist_char_list(state);
    let (board, info_share) = meeting_board(state);
    let team_v2 = team_v2(state);
    let name_card = state.get(&["nameCardStyle"]).unwrap_or_else(|| json!({}));
    let skin_selected = text(state, &["nameCardStyle", "skin", "selected"]);
    let medal_board = medal_board(state);

    json!({
        "nickName": nick_name,
        "nickNumber": nick_number,
        "uid": uid,
        "registerTs": register_ts,
        "mainStageProgress": main_stage_progress,
        "charCnt": char_cnt,
        "furnCnt": furn_cnt,
        "skinCnt": skin_cnt,
        "secretary": secretary,
        "secretarySkinId": secretary_skin,
        "resume": resume,
        "teamV2": team_v2,
        "serverName": server_name,
        "level": level,
        "avatar": avatar,
        "assistCharList": assist_char_list,
        "lastOnlineTime": last_online,
        "board": board,
        "infoShare": info_share,
        "recentVisited": 0,
        "skin": { "selected": skin_selected, "state": {} },
        "birthday": birthday,
        "medalBoard": medal_board,
        "nameCardStyle": name_card,
    })
}

fn text(state: &mut PlayerState, path: &[&str]) -> String {
    state.get_str(path).unwrap_or_default()
}

fn int(state: &mut PlayerState, path: &[&str]) -> i64 {
    state.get_i64(path).unwrap_or(0)
}

/// nickNumber 在存档里可能是字符串也可能是数字；协议要求字符串。
fn number_text(state: &mut PlayerState, path: &[&str]) -> String {
    match state.get(path) {
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// 助战干员列表：social.assistCharList 的槽位 + troop.chars 的干员数据。
///
/// 引用不存在的干员实例时跳过该槽（参考实现同样防御），避免好友列表 500。
fn assist_char_list(state: &mut PlayerState) -> Value {
    let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
        return json!([]);
    };
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(inst_id) = entry.get("charInstId").and_then(Value::as_i64) else {
            continue;
        };
        let key = inst_id.to_string();
        let Some(Value::Object(char)) = state.get(&["troop", "chars", key.as_str()]) else {
            continue;
        };
        let skill_index = entry.get("skillIndex").cloned().unwrap_or_else(|| json!(0));
        let mut view = json!({
            "charId": char.get("charId").cloned().unwrap_or(Value::Null),
            "skinId": char.get("skin").cloned().unwrap_or(Value::Null),
            "skills": char.get("skills").cloned().unwrap_or_else(|| json!([])),
            "mainSkillLvl": char.get("mainSkillLvl").cloned().unwrap_or_else(|| json!(0)),
            "skillIndex": skill_index,
            "evolvePhase": char.get("evolvePhase").cloned().unwrap_or_else(|| json!(0)),
            "favorPoint": char.get("favorPoint").cloned().unwrap_or_else(|| json!(0)),
            "potentialRank": char.get("potentialRank").cloned().unwrap_or_else(|| json!(0)),
            "level": char.get("level").cloned().unwrap_or_else(|| json!(0)),
            "crisisRecord": {},
            "crisisV2Record": {},
            "currentEquip": entry.get("currentEquip").cloned().unwrap_or(Value::Null),
            "equip": char.get("equip").cloned().unwrap_or_else(|| json!({})),
        });
        if let Some(current_tmpl) = entry.get("currentTmpl") {
            if let Some(object) = view.as_object_mut() {
                object.insert("currentTmpl".to_string(), current_tmpl.clone());
                object.insert(
                    "tmpl".to_string(),
                    char.get("tmpl").cloned().unwrap_or(Value::Null),
                );
            }
        }
        out.push(view);
    }
    Value::Array(out)
}

/// 会客室留言板：boardInfo（留言 id 列表）+ infoShare.ts。缺会客室时返回空板/0。
fn meeting_board(state: &mut PlayerState) -> (Value, i64) {
    let Some(Value::Object(rooms)) = state.get(&["building", "rooms", "MEETING"]) else {
        return (json!([]), 0);
    };
    let Some(slot_id) = rooms.keys().next().cloned() else {
        return (json!([]), 0);
    };
    let board = state
        .object_keys(&["building", "rooms", "MEETING", slot_id.as_str(), "board"])
        .unwrap_or_default();
    let info_share = state
        .get(&["building", "rooms", "MEETING", slot_id.as_str(), "infoShare", "ts"])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    (
        Value::Array(board.into_iter().map(Value::String).collect()),
        info_share,
    )
}

/// 干员密录（dexNav.teamV2）：每个队伍 → 已解锁条数。
fn team_v2(state: &mut PlayerState) -> Value {
    let Some(Value::Object(teams)) = state.get(&["dexNav", "teamV2"]) else {
        return json!({});
    };
    let mut out = Map::new();
    for (team, entries) in teams {
        let count = entries.as_object().map(|entries| entries.len() as i64).unwrap_or(0);
        out.insert(team, json!(count));
    }
    Value::Object(out)
}

/// 名片勋章板：自定义布局展开成 medal.custom.customs[customIndex]，模板展开成 groupId + medalList。
fn medal_board(state: &mut PlayerState) -> Value {
    let Some(Value::Object(board)) = state.get(&["social", "medalBoard"]) else {
        return json!({ "type": "EMPTY", "custom": null, "template": null });
    };
    let board_type = board
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("EMPTY")
        .to_string();
    if let Some(custom_index) = board.get("custom").and_then(Value::as_str) {
        if !custom_index.is_empty() {
            let custom = state
                .get(&["medal", "custom", "customs", custom_index])
                .unwrap_or(Value::Null);
            return json!({ "type": board_type, "custom": custom, "template": null });
        }
    }
    let group_id = board
        .get("template")
        .cloned()
        .unwrap_or_else(|| json!(""));
    let medal_list = board
        .get("templateMedalList")
        .cloned()
        .unwrap_or_else(|| json!([]));
    json!({
        "type": board_type,
        "custom": null,
        "template": { "groupId": group_id, "medalList": medal_list },
    })
}
