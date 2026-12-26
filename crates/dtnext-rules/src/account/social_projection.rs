//! Read projections for profiles, friend order and public social views.

pub mod social_profile {
    // 好友关系取自请求者快照，目标玩家仅提供可公开的名片字段。

    use std::collections::{BTreeMap, BTreeSet};
    use crate::reset::game_day_key;
    use dtnext_rules_core::prelude::*;
    use dtnext_data::record::strings;
    use dtnext_rules_core::character::{char_row, ProfileRow};
    use dtnext_state::ObjectRow;
    use serde::{Deserialize, Serialize};

    /// 从请求者快照提取的关系上下文；可跨分片传递，不包含私有分区或完整线索对象。
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    #[serde(default)]
    pub struct SocialProfileContext {
        pub viewer_uid: String,
        pub now: i64,
        pub phase_now: i64,
        pub visited_friend_ids: Vec<String>,
        /// 请求者当前有效库存中，按赠送者 uid 统计的线索张数，不是历史赠送总量。
        pub received_clue_count: BTreeMap<String, i64>,
    }

    pub fn social_profile_context(
        viewer: &mut PlayerState,
        viewer_uid: &str,
        now: i64,
        phase_now: i64,
    ) -> SocialProfileContext {
        // 旧名单只有 UTC 日编号。UTC 20:00 后同日访问可能属于上个游戏日，无法推断今日已访。
        let mut visited_friend_ids = if now.rem_euclid(86_400) < 20 * 3600
            && viewer.get_i64(&["dnExt", "meetingBoard", "visitCreditDay"])
                == Some(now.div_euclid(86_400))
        {
            viewer.get(&["dnExt", "meetingBoard", "visitCreditIds"])
                .as_ref().and_then(Value::as_array).into_iter().flatten()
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
                let ts = some_or!(visit.as_i64(), continue);
                if ts > 0 && ts <= now && game_day_key(ts) == business_day {
                    visited_friend_ids.insert(friend_uid);
                }
            }
        }
        let mut received_clue_count = BTreeMap::<String, i64>::new();
        if !viewer_uid.is_empty() {
            if let Some(room) = meeting_room(viewer) {
                for clue in live_clues(&room, now) {
                    let sender = some_or!(clue.get("uid").and_then(account_id), continue);
                    if sender.is_empty() || sender == viewer_uid {
                        continue;
                    }
                    let count = received_clue_count.entry(sender).or_default();
                    *count = (*count + 1).min(i32::MAX as i64);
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
        let info_share_visited = room.as_ref().and_then(|room| room["visitedUser"].as_array())
            .is_some_and(|users| users.iter().filter_map(account_id).any(|uid| uid == context.viewer_uid));
        let clue_receive_from_me = room.iter()
            .flat_map(|room| live_clues(room, context.now))
            .filter(|clue| account_id(&clue["uid"]).as_deref() == Some(context.viewer_uid.as_str()))
            .filter_map(|clue| clue_type(&clue["type"]))
            .collect::<BTreeSet<_>>();
        profile["infoShareVisited"] = json!(i32::from(info_share_visited));
        profile["clueSendToMe"] = json!(context.received_clue_count
            .get(target_uid).copied().unwrap_or(0).clamp(0, i32::MAX as i64));
        profile["clueReceiveFromMe"] = json!(clue_receive_from_me);
        profile["recentVisited"] = json!(context.visited_friend_ids.iter().any(|uid| uid == target_uid));
        profile
    }

    pub fn set_friend_private(state: &mut PlayerState, enabled: bool) -> RuleResult<bool> {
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
        let name_card = state.get(&["nameCardStyle"]).unwrap_or_else(|| json!({}));
        let skin_selected = name_card["skin"]["selected"].str_or_empty();
        let skin_templates = name_card["skin"].get("tmpl").cloned().unwrap_or_else(|| json!({}));
        let birthday = if profile_bool(state, &["nameCardStyle", "misc", "showBirthday"]) {
            state.get(&["status", "birthday"])
        } else {
            None
        }
        .unwrap_or_else(|| json!({ "month": 0, "day": 0 }));
        let (board, info_share) = meeting_board(state);
        let medal_board = medal_board(state);
        let medal_board_list = medal_board_list(state, package, &medal_board);

        let mut profile = json!({
            "uid": uid,
            "registerTs": int(state, &["status", "registerTs"]),
            "mainStageProgress": state.get(&["status", "mainStageProgress"]),
            "charCnt": state.object_len(&["troop", "chars"]).unwrap_or(0),
            "furnCnt": state.object_len(&["building", "furniture"]).unwrap_or(0),
            "skinCnt": state.object_len(&["skin", "characterSkins"]).unwrap_or(0),
            "resume": text(state, &["status", "resume"]),
            "teamV2": team_v2(state),
            "assistCharList": assist_char_list(state, package),
            "board": board,
            "infoShare": info_share,
            "infoShareVisited": 0,
            "clueSendToMe": 0,
            "clueReceiveFromMe": [],
            "activity": {},
            "skin": { "selected": skin_selected, "state": {}, "tmpl": skin_templates },
            "birthday": birthday,
            "medalBoard": medal_board,
            "medalBoardList": medal_board_list,
            "nameCardStyle": name_card,
        });
        fill_identity(state, &mut profile);
        profile
    }

    fn fill_identity(state: &mut PlayerState, profile: &mut Value) {
        profile["nickName"] = nickname(state).into();
        profile["nickNumber"] = nickname_number(state).into();
        profile["secretary"] = text(state, &["status", "secretary"]).into();
        profile["secretarySkinId"] = text(state, &["status", "secretarySkinId"]).into();
        profile["secretarySkinSp"] = profile_bool(state, &["status", "secretarySkinSp"]).into();
        profile["serverName"] = text(state, &["status", "serverName"]).into();
        profile["level"] = int(state, &["status", "level"]).into();
        profile["avatar"] = state.get(&["status", "avatar"]).unwrap_or(Value::Null);
        profile["lastOnlineTime"] = int(state, &["status", "lastOnlineTs"]).into();
        profile["recentVisited"] = false.into();
        profile["friendPrivate"] = profile_bool(state, &["setting", "friendPrivate"]).into();
    }

    pub fn assist_profile(state: &mut PlayerState, package: Option<&Package>) -> Option<Value> {
        let slots = assist_char_list(state, package);
        if slots.iter().all(Value::is_null) {
            return None;
        }
        let mut profile = Value::Object(Default::default());
        profile["assistCharList"] = Value::Array(slots);
        fill_identity(state, &mut profile);
        if let Some(package) = package {
            project_amiya_assist_templates(state, package, &mut profile);
        }
        Some(profile)
    }

    fn visit_fields(row: &ObjectRow<'_>, keys: &[&str]) -> Value {
        Value::Object(keys.iter().filter_map(|key| Some((key.to_string(), row.get_value(key)?))).collect())
    }

    fn visit_rows(state: &mut PlayerState, path: &[&str], keys: &[&str]) -> Value {
        Value::Object(state.object_rows(path).into_iter().flatten()
            .filter(|(_, row)| row.is_object())
            .map(|(id, row)| (id.to_string(), visit_fields(&row, keys)))
            .collect())
    }

    fn visit_layout(solution: &Value, meeting: bool) -> Value {
        let mut visual = Map::new();
        for key in ["wallPaper", "floor"] {
            if let Some(asset) = solution.get(key).filter(|asset| !meeting || asset.is_string()) {
                visual.insert(key.to_owned(), asset.clone());
            }
        }
        for key in ["carpet", "other"] {
            let items = solution[key].array_items().filter_map(|item| {
                let id = item["id"].as_str()?;
                let pos = item["coordinate"].as_object()?;
                // 会客室按整格布置且包含朝向，宿舍与私人房间允许小数坐标。
                let coordinate = if meeting {
                    let integer = |key: &str| i32::try_from(pos.get(key)?.as_i64()?).ok();
                    let mut coordinate = json!({"x": integer("x")?, "y": integer("y")?});
                    if let Some(dir) = integer("dir") {
                        coordinate["dir"] = Value::from(dir);
                    }
                    coordinate
                } else {
                    json!({"x": pos.get("x")?.as_f64()?, "y": pos.get("y")?.as_f64()?})
                };
                Some(json!({"id": id, "coordinate": coordinate}))
            }).collect();
            visual.insert(key.to_owned(), Value::Array(items));
        }
        Value::Object(visual)
    }

    /// 好友到访只展示建筑外观和驻员，不能下发库存、线索或访客记录。
    pub fn building_visit_snapshot(state: &mut PlayerState, uid: &str) -> Value {
        let name_card_skin = text(state, &["nameCardStyle", "skin", "selected"]);
        let name_card_tmpl = int(state, &["nameCardStyle", "skin", "tmpl", &name_card_skin]);
        let slots = visit_rows(state, &["building", "roomSlots"],
            &["level", "state", "roomId", "charInstIds", "completeConstructTime"]);
        let chars = visit_rows(state, &["building", "chars"],
            &["charId", "roomSlotId", "index", "skinIdInVisit"]);
        let mut rooms = Map::new();
        for kind in ["DORMITORY", "PRIVATE", "MEETING"] {
            let meeting = kind == "MEETING";
            let mut group = Map::new();
            for (id, room) in state.object_rows(&["building", "rooms", kind]).into_iter().flatten() {
                if !room.is_object() || (meeting && slots[id.as_ref()]["roomId"].as_str() != Some(kind)) {
                    continue;
                }
                let mut view = if meeting { json!({}) } else { visit_fields(&room, &["comfort"]) };
                match room.get_value("diySolution") {
                    Some(solution) if solution.is_object() => {
                        view["diySolution"] = visit_layout(&solution, meeting);
                    }
                    _ if meeting => continue,
                    Some(value) => view["diySolution"] = value,
                    None => {}
                }
                if kind == "PRIVATE" {
                    if let Some(owners) = room.get_value("owners").filter(Value::is_array) {
                        view["owners"] = owners;
                    }
                }
                group.insert(id.to_string(), view);
            }
            if !meeting || !group.is_empty() {
                rooms.insert(kind.to_owned(), Value::Object(group));
            }
        }
        let avatar = state.object_row(&["status", "avatar"]).filter(ObjectRow::is_object)
            .map(|row| visit_fields(&row, &["type", "id"]));
        json!({
            "owner": {
                "uid": uid, "nickName": nickname(state),
                "nickNumber": nickname_number(state),
                "level": state.get_i64(&["status", "level"]).unwrap_or(1),
                "avatar": avatar,
                "secretary": text(state, &["status", "secretary"]),
                "secretarySkinId": text(state, &["status", "secretarySkinId"]),
                "secretarySkinSp": profile_bool(state, &["status", "secretarySkinSp"]),
                "nameCardSkinId": name_card_skin,
                "nameCardSkinTmpl": name_card_tmpl,
            },
            "chars": chars, "roomSlots": slots, "rooms": rooms,
            "music": {"selected": text(state, &["building", "music", "selected"])},
        })
    }

    fn account_id(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => number.as_u64().map(|uid| uid.to_string()),
            _ => None,
        }
    }

    /// 客户端按阵营名称查 clue_data.ClueTypes 后转换成编号；协议仍传 RHINE 等 type 名称。
    fn clue_type(value: &Value) -> Option<&str> {
        value.as_str().filter(|text| !text.is_empty())
    }

    fn meeting_slot_id(state: &mut PlayerState) -> Option<String> {
        state.object_keys(&["building", "rooms", "MEETING"])?.into_iter().next()
    }

    fn meeting_room(state: &mut PlayerState) -> Option<Value> {
        let slot = meeting_slot_id(state)?;
        state.get(&["building", "rooms", "MEETING", &slot])
    }

    // 上板线索仍在 ownStock。待接收和已入库的线索都算持有，只对未过期项去重。
    fn live_clues(room: &Value, now: i64) -> impl Iterator<Item = &Value> {
        let mut ids = BTreeSet::new();
        ["ownStock", "receiveStock"].into_iter()
            .filter_map(move |key| room[key].as_array())
            .flatten()
            .filter(move |&clue| {
                clue["ts"].as_i64().is_none_or(|expiry| expiry > now)
                    && clue["id"].as_str().is_some_and(|id| !id.is_empty() && ids.insert(id))
            })
    }

    pub fn nickname(state: &mut PlayerState) -> String {
        text(state, &["status", "nickName"])
    }

    /// nickNumber 在存档中可能是字符串或数字，协议要求字符串。
    pub fn nickname_number(state: &mut PlayerState) -> String {
        match state.get(&["status", "nickNumber"]) {
            Some(Value::String(text)) => text,
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        }
    }

    fn text(state: &mut PlayerState, path: &[&str]) -> String {
        state.get_str(path).unwrap_or_default()
    }

    fn int(state: &mut PlayerState, path: &[&str]) -> i64 {
        state.get_i64_or_zero(path)
    }

    /// 空槽和失效引用投影为 null，保留下标供原生客户端读取。
    fn assist_char_list(state: &mut PlayerState, package: Option<&Package>) -> Vec<Value> {
        let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
            return Vec::new();
        };
        let mut out = vec![Value::Null; entries.len()];
        if !entries.iter().any(|entry| entry["charInstId"].as_i64().is_some()) {
            return out;
        }
        let Some(slots) = crate::social_ops::AssistSlots::load(state, package) else { return out };
        for (slot, entry) in entries.into_iter().take(slots.unlocked).enumerate() {
            let Some(inst_id) = entry["charInstId"].as_i64() else { continue };
            let Some(operator) = char_row(state, inst_id) else { continue };
            let Some(base) = operator.get_str("charId").map(|id| id.into_owned()) else { continue };
            // 转职前发布的基础职业仍使用顶层助战选项，但进度可能已迁到 tmpl[charId]。
            let simple = entry["currentTmpl"].as_str().is_none_or(str::is_empty);
            let base_profile = if simple {
                let Some(profile) = ProfileRow::for_selection(operator, &base) else { continue };
                profile.data
            } else {
                operator
            };
            let number = |field| operator.get_value(field).unwrap_or_else(|| 0.into());
            let mut view = json!({
                "charId": base,
                "skinId": base_profile.get_value("skin").or_else(|| base_profile.get_value("skinId")),
                "skills": null,
                "mainSkillLvl": number("mainSkillLvl"),
                "skillIndex": entry.get("skillIndex").cloned().unwrap_or_else(|| json!(0)),
                "evolvePhase": number("evolvePhase"),
                "favorPoint": 0,
                "potentialRank": number("potentialRank"),
                "level": number("level"),
                "crisisRecord": {},
                "crisisV2Record": {},
                "currentEquip": entry["currentEquip"],
                "equip": null,
            });
            view["skills"] = base_profile.get_value("skills").unwrap_or_else(|| json!([]));
            view["equip"] = base_profile.get_value("equip").unwrap_or_else(|| json!({}));
            if let Some(current_tmpl) = entry.get("currentTmpl") {
                view["currentTmpl"] = current_tmpl.clone();
            }
            if let Some(Value::Object(mut templates)) = operator.get_value("tmpl") {
                for (id, profile) in &mut templates {
                    let profile = some_or!(profile.as_object_mut(), continue);
                    if let Some(skin) = profile.get("skin").cloned() {
                        profile.insert("skinId".to_owned(), skin);
                    }
                    let selected = if simple && view["charId"] == id.as_str() { &view } else { &entry["tmpl"][id] };
                    if selected.is_object() {
                        profile.insert("skillIndex".to_owned(), selected.get("skillIndex").cloned().unwrap_or_else(|| json!(0)));
                        profile.insert("currentEquip".to_owned(), selected["currentEquip"].clone());
                    }
                }
                view["tmpl"] = Value::Object(templates);
            }
            // SharedCharData.favorPoint 要求整数，仅在投影时取整以保留基建累计的小数。
            let saved_favor = operator.get_f64("favorPoint");
            let favor = package
                .and_then(|pkg| dtnext_rules_core::favor::shared_for_display(state, pkg, &base))
                .or(saved_favor)
                .filter(|value| value.is_finite())
                .map(|value| value.floor().clamp(0.0, i32::MAX as f64) as i64)
                .unwrap_or(0);
            view["favorPoint"] = favor.into();
            out[slot] = view;
        }
        out
    }

    pub fn project_amiya_assist_templates(
        state: &mut PlayerState,
        package: &Package,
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
            let mut templates = match slot.get_mut("tmpl").map(Value::take) {
                Some(Value::Object(templates)) => templates,
                _ => Map::new(),
            };
            let Some(shared) = slot.as_object() else { continue };
            for id in strings(Some(forms)).chain(std::iter::once(AMIYA)) {
                if id != AMIYA && !template_unlocked(state, package, id) {
                    templates.remove(id);
                    continue;
                }
                if templates.get(id).is_some_and(Value::is_object) {
                    continue;
                }
                if let Some(mut template) = initial_template_profile(package, shared, AMIYA, id) {
                    let skill = if id == AMIYA && slot["currentTmpl"].as_str().is_none_or(str::is_empty) {
                        template.insert("currentEquip".to_owned(), slot["currentEquip"].clone());
                        slot["skillIndex"].clone()
                    } else {
                        template["defaultSkillIndex"].clone()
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

    fn meeting_board(state: &mut PlayerState) -> (Vec<String>, i64) {
        let Some(slot) = meeting_slot_id(state) else { return (Vec::new(), 0) };
        let board = state.object_keys(&["building", "rooms", "MEETING", &slot, "board"]).unwrap_or_default();
        let share = int(state, &["building", "rooms", "MEETING", &slot, "infoShare", "ts"]);
        (board, share)
    }

    fn team_v2(state: &mut PlayerState) -> Value {
        Value::Object(state.object_rows(&["dexNav", "teamV2"]).into_iter().flatten()
            .map(|(id, team)| (id.to_string(), Value::from(team.field_count().unwrap_or(0))))
            .collect())
    }

    fn medal_board(state: &mut PlayerState) -> Value {
        let Some(Value::Object(board)) = state.get(&["social", "medalBoard"]) else {
            return json!({ "type": "EMPTY", "custom": null, "template": null });
        };
        let board_type = board.field_str("type")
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
        state.get(&["medal", "custom", "customs", index])
            .filter(Value::is_object).unwrap_or(Value::Null)
    }

    const PLAYER_MEDAL_BOARD_LIST: &[&str] = &["social", "medalBoardList"];

    // 本人名片使用 PlayerMedalBoard 的 JSON 别名，请求和存档仍用原字段名。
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
}

pub mod social_sort {
    use dtnext_rules_core::some_or;
    use dtnext_data::Package;
    use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
    use dtnext_state::PlayerState;
    use serde_json::{json, Map, Value};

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
            if !matches!(activity_type, "TEAM_QUEST" | "AUTOCHESS_SEASON") {
                continue;
            }
            if activity_type == "AUTOCHESS_SEASON" && dtnext_rules_core::activity::is_legacy_autochess(activity_id) {
                if let Some(public) = current(state, activity_type, activity_id) {
                    insert(&mut activities, activity_type, activity_id, public);
                }
                continue;
            }
            let basic = some_or!(package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id), continue);
            if basic.str("Id") != Some(activity_id)
                || basic
                    .i64("Type")
                    .and_then(|value| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, value))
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
            let public = some_or!(public, continue);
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
}
