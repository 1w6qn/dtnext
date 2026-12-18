//! 好友名片的公共资料来自被查询玩家，关系字段来自请求者快照，私有活动数据不公开。

use std::collections::{BTreeMap, BTreeSet};

use crate::reset::game_day_key;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// 从请求者快照提取的关系上下文；可跨分片传递，不包含私有分区或完整线索对象。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SocialProfileContext {
    pub viewer_uid: String,
    pub now: i64,
    pub phase_now: i64,
    /// 当前业务日内，已成功记录访问的好友 uid。
    pub visited_friend_ids: Vec<String>,
    /// 请求者当前有效库存中，按赠送者 uid 统计的线索张数，不是历史赠送总量。
    pub received_clue_count: BTreeMap<String, i64>,
}

/// 一批好友资料共用同一份请求者快照，按 UTC+8 04:00 切日。
pub fn social_profile_context(
    viewer: &mut PlayerState,
    viewer_uid: &str,
    now: i64,
    phase_now: i64,
) -> SocialProfileContext {
    // 旧名单只有 UTC 日编号，没有各次访问的时间。UTC 20:00（本地04:00）以后，
    // 同一 UTC 日里的访问可能属于前一个业务日，此时不能拿旧名单推断“今日已访”。
    let mut visited_friend_ids = if now.rem_euclid(86_400) < 20 * 3600
        && viewer.get_i64(&["dnExt", "meetingBoard", "visitCreditDay"])
            == Some(now.div_euclid(86_400))
    {
        viewer
            .get(&["dnExt", "meetingBoard", "visitCreditIds"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(account_id)
            .filter(|id| !id.is_empty() && id != viewer_uid)
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };
    if let Some(Value::Object(last_visits)) =
        viewer.get(&["dnExt", "socialRelations", "lastVisits"])
    {
        let business_day = game_day_key(now);
        for (friend_uid, visit) in last_visits {
            // 新的逐好友时间戳优先；已知过期/无效时间也不得被旧名单重新判真。
            visited_friend_ids.remove(&friend_uid);
            if friend_uid.is_empty() || friend_uid == viewer_uid {
                continue;
            }
            let Some(ts) = visit.as_i64() else {
                continue;
            };
            if ts > 0 && ts <= now && game_day_key(ts) == business_day {
                visited_friend_ids.insert(friend_uid);
            }
        }
    }
    let mut received_clue_count = BTreeMap::<String, i64>::new();
    if !viewer_uid.is_empty() {
        if let Some(room) = meeting_room(viewer) {
            for clue in live_clues(&room, now) {
                let Some(sender) = clue.get("uid").and_then(account_id) else {
                    continue;
                };
                if sender.is_empty() || sender == viewer_uid {
                    continue;
                }
                let count = received_clue_count.entry(sender).or_default();
                *count = count.saturating_add(1).min(i32::MAX as i64);
            }
        }
    }
    SocialProfileContext {
        viewer_uid: viewer_uid.to_string(),
        now,
        phase_now,
        visited_friend_ids: visited_friend_ids.into_iter().collect(),
        received_clue_count,
    }
}

/// 拼好友名片并叠加请求者视角的关系字段；不会写任一玩家状态。
pub fn social_profile_for(
    target: &mut PlayerState,
    target_uid: &str,
    context: &SocialProfileContext,
    package: Option<&Package>,
) -> Value {
    let mut profile = social_profile_with_package(target, target_uid, package);
    // 没有请求者身份时不猜测关系，自查询也不能将自产/旧版自环线索算作好友赠送。
    if context.viewer_uid.is_empty() || context.viewer_uid == target_uid {
        return profile;
    }
    let room = meeting_room(target);
    let info_share_visited = room
        .as_ref()
        .and_then(|room| room.get("visitedUser"))
        .and_then(Value::as_array)
        .is_some_and(|users| {
            users
                .iter()
                .filter_map(account_id)
                .any(|uid| uid == context.viewer_uid)
        });
    let clue_receive_from_me = room
        .as_ref()
        .map(|room| {
            live_clues(room, context.now)
                .into_iter()
                .filter(|clue| {
                    clue.get("uid").and_then(account_id).as_deref()
                        == Some(context.viewer_uid.as_str())
                })
                .filter_map(|clue| clue.get("type").and_then(clue_type))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Some(object) = profile.as_object_mut() {
        object.insert(
            "infoShareVisited".to_string(),
            json!(i32::from(info_share_visited)),
        );
        object.insert(
            "clueSendToMe".to_string(),
            json!(context
                .received_clue_count
                .get(target_uid)
                .copied()
                .unwrap_or(0)
                .clamp(0, i32::MAX as i64)),
        );
        object.insert("clueReceiveFromMe".to_string(), json!(clue_receive_from_me));
        object.insert(
            "recentVisited".to_string(),
            json!(context
                .visited_friend_ids
                .iter()
                .any(|uid| uid == target_uid)),
        );
    }
    profile
}

pub fn set_friend_private(state: &mut PlayerState, enabled: bool) -> Result<bool, crate::RuleError> {
    Ok(state.set_value(&["setting", "friendPrivate"], json!(enabled))?)
}

pub fn accepts_friend_requests(state: &mut PlayerState) -> bool {
    !profile_bool(state, &["setting", "friendPrivate"])
}

fn profile_bool(state: &mut PlayerState, path: &[&str]) -> bool {
    state.get(path)
        .and_then(|value| value.as_bool().or_else(|| value.as_i64().map(|v| v != 0)))
        .unwrap_or(false)
}

/// uid 为目标账号 ID，可能与 status.uid 不同。需要请求者关系时使用 social_profile_for。
pub fn social_profile(state: &mut PlayerState, uid: &str) -> Value {
    social_profile_with_package(state, uid, None)
}

pub fn social_profile_with_package(
    state: &mut PlayerState, uid: &str, package: Option<&Package>,
) -> Value {
    let nick_name = nickname(state);
    let nick_number = nickname_number(state);
    let level = int(state, &["status", "level"]);
    let register_ts = int(state, &["status", "registerTs"]);
    let main_stage_progress = state
        .get(&["status", "mainStageProgress"])
        .unwrap_or(Value::Null);
    let secretary = text(state, &["status", "secretary"]);
    let secretary_skin = text(state, &["status", "secretarySkinId"]);
    let secretary_skin_sp = state
        .get(&["status", "secretarySkinSp"])
        .and_then(|value| value.as_bool().or_else(|| value.as_i64().map(|v| v != 0)))
        .unwrap_or(false);
    let resume = text(state, &["status", "resume"]);
    let server_name = text(state, &["status", "serverName"]);
    let avatar = state.get(&["status", "avatar"]).unwrap_or(Value::Null);
    let birthday = if profile_bool(state, &["nameCardStyle", "misc", "showBirthday"]) {
        state.get(&["status", "birthday"])
    } else {
        None
    }
    .unwrap_or_else(|| json!({ "month": 0, "day": 0 }));
    let friend_private = !accepts_friend_requests(state);
    let last_online = int(state, &["status", "lastOnlineTs"]);
    // 自己的原生名片取 troop.chars.Count；下一实例号并不是名单总数。
    let char_cnt = state.object_len(&["troop", "chars"]).unwrap_or(0);
    let furn_cnt = state.object_len(&["building", "furniture"]).unwrap_or(0);
    let skin_cnt = state.object_len(&["skin", "characterSkins"]).unwrap_or(0);
    let assist_char_list = assist_char_list(state, package);
    let (board, info_share) = meeting_board(state);
    let team_v2 = team_v2(state);
    let name_card = state.get(&["nameCardStyle"]).unwrap_or_else(|| json!({}));
    let skin_selected = text(state, &["nameCardStyle", "skin", "selected"]);
    let skin_templates = state
        .get(&["nameCardStyle", "skin", "tmpl"])
        .unwrap_or_else(|| json!({}));
    let medal_board = medal_board(state);
    let medal_board_list = medal_board_list(state, package, &medal_board);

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
        "secretarySkinSp": secretary_skin_sp,
        "resume": resume,
        "teamV2": team_v2,
        "serverName": server_name,
        "level": level,
        "avatar": avatar,
        "assistCharList": assist_char_list,
        "lastOnlineTime": last_online,
        "board": board,
        "infoShare": info_share,
        "infoShareVisited": 0,
        "clueSendToMe": 0,
        "clueReceiveFromMe": [],
        "activity": {},
        "recentVisited": false,
        "skin": { "selected": skin_selected, "state": {}, "tmpl": skin_templates },
        "friendPrivate": friend_private,
        "birthday": birthday,
        "medalBoard": medal_board,
        "medalBoardList": medal_board_list,
        "nameCardStyle": name_card,
    })
}

/// 好友到访场景只需要建筑外观和驻员，不下发产线、库存、线索或其他玩家的访客记录。
pub fn building_visit_snapshot(state: &mut PlayerState, uid: &str) -> Value {
    fn fields(value: &Value, keys: &[&str]) -> Value {
        Value::Object(keys.iter().filter_map(|key| {
            Some((key.to_string(), value.get(*key)?.clone()))
        }).collect())
    }
    fn rows(value: Option<Value>, keys: &[&str]) -> Value {
        Value::Object(value.and_then(|value| value.as_object().cloned()).unwrap_or_default()
            .into_iter().filter(|(_, row)| row.is_object())
            .map(|(id, row)| (id, fields(&row, keys))).collect())
    }
    let status = state.get(&["status"]).unwrap_or(Value::Null);
    let name_card_skin = text(state, &["nameCardStyle", "skin", "selected"]);
    let name_card_tmpl = state.get_i64(&["nameCardStyle", "skin", "tmpl", &name_card_skin]).unwrap_or(0);
    let slots = rows(state.get(&["building", "roomSlots"]),
        &["level", "state", "roomId", "charInstIds", "completeConstructTime"]);
    let chars = rows(state.get(&["building", "chars"]),
        &["charId", "roomSlotId", "index", "skinIdInVisit"]);
    let mut rooms = Map::new();
    for kind in ["DORMITORY", "PRIVATE"] {
        let mut group = rows(state.get(&["building", "rooms", kind]),
            &["comfort", "diySolution"]);
        for (id, room) in group.as_object_mut().expect("room map") {
            if let Some(solution) = room.get_mut("diySolution").filter(|s| s.is_object()) {
                let mut visual = fields(solution, &["wallPaper", "floor"]);
                for key in ["carpet", "other"] {
                    let items = solution[key].as_array().into_iter().flatten().filter_map(|item| {
                        let id = item["id"].as_str()?;
                        let pos = item["coordinate"].as_object()?;
                        Some(json!({"id": id, "coordinate": {
                            "x": pos.get("x")?.as_f64()?, "y": pos.get("y")?.as_f64()?,
                        }}))
                    }).collect::<Vec<_>>();
                    visual[key] = json!(items);
                }
                *solution = visual;
            }
            if kind == "PRIVATE" {
                if let Some(owners) = state.get(&["building", "rooms", kind, id, "owners"]).filter(Value::is_array) {
                    room["owners"] = owners;
                }
            }
        }
        rooms.insert(kind.to_string(), group);
    }
    // The native visiting furniture/modifier managers read the meeting layout too.
    // Read only the visual solution, never the host's clue/share/message state.
    let mut meeting = Map::new();
    for id in state.object_keys(&["building", "rooms", "MEETING"]).unwrap_or_default() {
        if slots[&id]["roomId"].as_str() != Some("MEETING") {
            continue;
        }
        let Some(solution) = state.get(&["building", "rooms", "MEETING", &id, "diySolution"])
            .filter(Value::is_object)
        else {
            continue;
        };
        let mut visual = Map::new();
        for key in ["wallPaper", "floor"] {
            if let Some(asset) = solution[key].as_str() {
                visual.insert(key.to_owned(), Value::from(asset));
            }
        }
        for key in ["carpet", "other"] {
            let items = solution[key].as_array().into_iter().flatten().filter_map(|item| {
                let id = item["id"].as_str()?;
                let pos = item["coordinate"].as_object()?;
                let integer = |key| i32::try_from(pos.get(key)?.as_i64()?).ok();
                let mut coordinate = json!({"x": integer("x")?, "y": integer("y")?});
                if let Some(dir) = integer("dir") {
                    coordinate["dir"] = Value::from(dir);
                }
                Some(json!({"id": id, "coordinate": coordinate}))
            }).collect::<Vec<_>>();
            visual.insert(key.to_owned(), Value::Array(items));
        }
        meeting.insert(id, json!({"diySolution": visual}));
    }
    if !meeting.is_empty() {
        rooms.insert("MEETING".to_owned(), Value::Object(meeting));
    }
    json!({
        "owner": {
            "uid": uid, "nickName": status["nickName"].as_str().unwrap_or_default(),
            "nickNumber": number_text(state, &["status", "nickNumber"]),
            "level": status["level"].as_i64().unwrap_or(1),
            "avatar": status["avatar"].as_object().map(|_| fields(&status["avatar"], &["type", "id"])),
            "secretary": status["secretary"].as_str().unwrap_or_default(),
            "secretarySkinId": status["secretarySkinId"].as_str().unwrap_or_default(),
            "secretarySkinSp": profile_bool(state, &["status", "secretarySkinSp"]),
            "nameCardSkinId": name_card_skin,
            "nameCardSkinTmpl": name_card_tmpl,
        },
        "chars": chars, "roomSlots": slots, "rooms": rooms,
        "music": {"selected": state.get_str(&["building", "music", "selected"]).unwrap_or_default()},
    })
}

/// 账号 id 兼容客户端线索对象的 int uid 与已有存档中的 string uid。
fn account_id(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => number.as_u64().map(|uid| uid.to_string()),
        _ => None,
    }
}

/// 客户端按阵营名称查 clue_data.ClueTypes 后转换成编号；协议仍传 RHINE 等 type 名称。
fn clue_type(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn meeting_room(state: &mut PlayerState) -> Option<Value> {
    let rooms = state.get(&["building", "rooms", "MEETING"])?;
    rooms.as_object()?.values().next().cloned()
}

/// 上板线索仍在 ownStock；待接收与已入库线索均属于目前持有的外来线索。
/// 重复 id 不重复计数，已过期线索不因尚未触发基建结算而继续出现在关系资料里。
fn live_clues(room: &Value, now: i64) -> Vec<&Value> {
    let mut ids = BTreeSet::new();
    let mut clues = Vec::new();
    for key in ["ownStock", "receiveStock"] {
        let Some(stock) = room.get(key).and_then(Value::as_array) else {
            continue;
        };
        for clue in stock {
            let Some(id) = clue.get("id").and_then(Value::as_str) else {
                continue;
            };
            if id.is_empty() || ids.contains(id) {
                continue;
            }
            if clue
                .get("ts")
                .and_then(Value::as_i64)
                .is_some_and(|expiry| expiry <= now)
            {
                continue;
            }
            ids.insert(id);
            clues.push(clue);
        }
    }
    clues
}

pub fn nickname(state: &mut PlayerState) -> String {
    text(state, &["status", "nickName"])
}

pub fn nickname_number(state: &mut PlayerState) -> String {
    number_text(state, &["status", "nickNumber"])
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

/// 空槽和失效引用投影为 null，保留下标供原生客户端读取。
fn assist_char_list(state: &mut PlayerState, package: Option<&Package>) -> Value {
    let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
        return json!([]);
    };
    let mut out = Vec::with_capacity(entries.len());
    let unlocked = crate::meeting_board::unlocked_assist_slots(state);
    for (slot, entry) in entries.into_iter().enumerate() {
        if entry.is_null() || slot >= unlocked {
            out.push(Value::Null);
            continue;
        }
        let Some(inst_id) = entry.get("charInstId").and_then(Value::as_i64) else {
            out.push(Value::Null);
            continue;
        };
        let key = inst_id.to_string();
        let Some(Value::Object(char)) = state.get(&["troop", "chars", key.as_str()]) else {
            out.push(Value::Null);
            continue;
        };
        // 转职前发布的基础职业仍使用顶层助战选项，但技能、皮肤和模组进度已迁到 tmpl。
        let base = char.get("charId").and_then(Value::as_str).unwrap_or_default();
        let simple = entry["currentTmpl"].as_str().is_none_or(str::is_empty);
        let base_profile = char.get("tmpl")
            .and_then(|profiles| profiles.get(base))
            .and_then(Value::as_object)
            .filter(|_| simple)
            .unwrap_or(&char);
        let skill_index = entry.get("skillIndex").cloned().unwrap_or_else(|| json!(0));
        // SharedCharData.favorPoint 要求整数，仅在投影时取整以保留基建累计的小数。
        let favor_point = package
            .and_then(|pkg| crate::progression::favor::shared_for_display(state, pkg, char.get("charId")?.as_str()?))
            .or_else(|| char.get("favorPoint").and_then(Value::as_f64))
            .filter(|value| value.is_finite())
            .map(|value| value.floor().clamp(0.0, i32::MAX as f64) as i64)
            .unwrap_or(0);
        let mut view = json!({
            "charId": char.get("charId").cloned().unwrap_or(Value::Null),
            "skinId": base_profile.get("skin").or_else(|| base_profile.get("skinId")).cloned().unwrap_or(Value::Null),
            "skills": base_profile.get("skills").cloned().unwrap_or_else(|| json!([])),
            "mainSkillLvl": char.get("mainSkillLvl").cloned().unwrap_or_else(|| json!(0)),
            "skillIndex": skill_index,
            "evolvePhase": char.get("evolvePhase").cloned().unwrap_or_else(|| json!(0)),
            "favorPoint": favor_point,
            "potentialRank": char.get("potentialRank").cloned().unwrap_or_else(|| json!(0)),
            "level": char.get("level").cloned().unwrap_or_else(|| json!(0)),
            "crisisRecord": {},
            "crisisV2Record": {},
            "currentEquip": entry.get("currentEquip").cloned().unwrap_or(Value::Null),
            "equip": base_profile.get("equip").cloned().unwrap_or_else(|| json!({})),
        });
        if let Some(current_tmpl) = entry.get("currentTmpl") {
            view["currentTmpl"] = current_tmpl.clone();
        }
        if let Some(mut templates) = char.get("tmpl").and_then(Value::as_object).cloned() {
            for (id, profile) in &mut templates {
                let Some(profile) = profile.as_object_mut() else {
                    continue;
                };
                if let Some(skin) = profile.get("skin").cloned() {
                    profile.insert("skinId".to_owned(), skin);
                }
                let selected = if simple && id == base { &view } else { &entry["tmpl"][id] };
                if selected.is_object() {
                    profile.insert("skillIndex".to_owned(), selected.get("skillIndex").cloned().unwrap_or_else(|| json!(0)));
                    profile.insert("currentEquip".to_owned(), selected["currentEquip"].clone());
                }
            }
            view["tmpl"] = Value::Object(templates);
        }
        out.push(view);
    }
    Value::Array(out)
}

/// 补齐提供者已经解锁、但还未切换过的阿米娅形态，不改变原槽位选中的形态。
pub fn project_amiya_assist_templates(
    state: &mut PlayerState,
    package: &dtnext_data::Package,
    profile: &mut Value,
) {
    use dtnext_rules_core::character::{
        initial_template_profile, template_unlocked, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER,
    };
    const AMIYA: &str = "char_002_amiya";
    let Some(forms) = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, AMIYA)
        .and_then(|patch| patch.list("TmplIds")) else { return; };
    let Some(slots) = profile["assistCharList"].as_array_mut() else { return; };
    for slot in slots.iter_mut().filter(|slot| slot["charId"].as_str() == Some(AMIYA)) {
        let Some(shared) = slot.as_object().cloned() else { continue; };
        let mut templates = shared.get("tmpl").and_then(Value::as_object).cloned().unwrap_or_default();
        for id in (0..forms.len()).filter_map(|i| forms.str(i)).chain(std::iter::once(AMIYA)) {
            if id != AMIYA && !template_unlocked(state, package, id) {
                templates.remove(id);
                continue;
            }
            if templates.get(id).is_some_and(Value::is_object) {
                continue;
            }
            if let Some(mut template) = initial_template_profile(package, &shared, AMIYA, id) {
                let skill = if id == AMIYA && slot["currentTmpl"].as_str().is_none_or(str::is_empty) {
                    template.insert("currentEquip".to_owned(), slot["currentEquip"].clone());
                    slot["skillIndex"].clone()
                } else {
                    template.get("defaultSkillIndex").cloned().unwrap_or_else(|| json!(-1))
                };
                template.insert("skillIndex".to_owned(), skill);
                templates.insert(id.to_owned(), Value::Object(template));
            }
        }
        if slot["currentTmpl"].as_str().is_some_and(|id| id != AMIYA && !templates.contains_key(id)) {
            slot["currentTmpl"] = json!(AMIYA);
        }
        slot["tmpl"] = Value::Object(templates);
    }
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
        .get(&[
            "building",
            "rooms",
            "MEETING",
            slot_id.as_str(),
            "infoShare",
            "ts",
        ])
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
        let count = entries
            .as_object()
            .map(|entries| entries.len() as i64)
            .unwrap_or(0);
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
    if board_type == "CUSTOM" {
        if let Some(index) = board.get("customIndex").or_else(|| board.get("custom")).and_then(Value::as_str) {
            return json!({ "type": board_type, "custom": custom_medal_layout(state, index), "template": null });
        }
    } else if board_type == "TEMPLATE" {
        let group = board.get("templateGroupId").or_else(|| board.get("template"))
            .and_then(Value::as_str).unwrap_or_default();
        let medals = board.get("templateMedalList").cloned().unwrap_or_else(|| json!([]));
        return json!({"type":board_type,"custom":null,"template":{"groupId":group,"medalList":medals}});
    }
    json!({"type":"EMPTY","custom":null,"template":null})
}

fn custom_medal_layout(state: &mut PlayerState, index: &str) -> Value {
    match state.get(&["medal", "custom", "customs", index]) {
        Some(value @ Value::Object(_)) => value,
        Some(Value::String(text)) => dtnext_json::from_str::<Value>(&text).ok()
            .filter(Value::is_object).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

const PLAYER_MEDAL_BOARD_LIST: &[&str] = &["social", "medalBoardList"];

/// Own-player JSON uses PlayerMedalBoard's JsonProperty names. Keep request
/// names and the stored rows independent from this projection.
pub fn own_medal_boards_for_wire(state: &mut PlayerState) -> Option<Value> {
    let mut projected = state.get(PLAYER_MEDAL_BOARD_LIST)?;
    let mut changed = false;
    for row in projected.as_array_mut()? {
        let Some(row) = row.as_object_mut() else { continue };
        for (stored, wire) in [("customIndex", "custom"), ("templateGroupId", "template")] {
            if let Some(reference) = row.remove(stored) {
                row.entry(wire).or_insert(reference);
                changed = true;
            }
        }
    }
    changed.then_some(projected)
}

fn medal_board_reference<'a>(board: &'a Value, wire: &str, stored: &str) -> Option<&'a str> {
    [wire, stored].into_iter().find_map(|key| {
        board.get(key).and_then(Value::as_str).filter(|reference| !reference.is_empty())
    })
}

fn medal_board_list(state: &mut PlayerState, package: Option<&Package>, legacy: &Value) -> Vec<Value> {
    let selections = match state.get(PLAYER_MEDAL_BOARD_LIST) {
        Some(Value::Array(list)) => list,
        _ => state.get(&["social"]).and_then(|social| social.as_object()
            .map(crate::social_ops::legacy_medal_board_list)).unwrap_or_default(),
    };
    selections.into_iter().filter_map(|board| {
        match board.get("type")? {
            v if v.as_str() == Some("CUSTOM") || v.as_i64() == Some(1) => {
                let index = medal_board_reference(&board, "custom", "customIndex")?;
                let layout = custom_medal_layout(state, index);
                if layout.is_null() { return None; }
                Some(json!({"type":"CUSTOM","custom":layout,"template":null}))
            }
            v if v.as_str() == Some("TEMPLATE") || v.as_i64() == Some(2) => {
                let group = medal_board_reference(&board, "template", "templateGroupId")?;
                let medals = package.and_then(|package| crate::social_ops::owned_template_medals(state, package, group))
                    .map(|ids| json!(ids))
                    .or_else(|| (legacy.pointer("/template/groupId").and_then(Value::as_str) == Some(group))
                        .then(|| legacy.pointer("/template/medalList").cloned()).flatten())
                    .unwrap_or_else(|| json!([]));
                Some(json!({"type":"TEMPLATE","custom":null,"template":{"groupId":group,"medalList":medals}}))
            }
            v if v.as_str() == Some("EMPTY") || v.as_i64() == Some(0) =>
                Some(json!({"type":"EMPTY","custom":null,"template":null})),
            _ => None,
        }
    }).collect()
}
