//! Account-side social operations. Sender and receiver state changes have distinct receipts.

pub mod social_ops {
    use std::collections::HashSet;
    use dtnext_data::record::strings;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::character::{
        char_object, character_rarity, template_unlocked, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE,
        GAME_DATA_CLASS, GAME_DATA_TABLE, PATCH_CHARS_CONTAINER, PATCH_INFOS_CONTAINER,
    };
    use dtnext_rules_core::squad::{slot_skill_index, slot_string};
    use dtnext_rules_core::tables::{MEDAL_CONTAINER, UNIEQUIP_TABLE};

    pub use dtnext_rules_core::tables::{MEDAL_TABLE, MEDAL_CLASS as MEDAL_ROOT_CLASS};

    const ASSIST_LIST: &[&str] = &["social", "assistCharList"];

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct AssistOutcome {
        pub count: usize,
    }

    fn assist_limits(package: Option<&Package>) -> Option<(&Package, Vec<i64>)> {
        let package = package?;
        let slots = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?.list("FriendAssistRarityLimit")?;
        if slots.is_empty() {
            return None;
        }
        // 缺失的星级限制不能跳过，否则后续栏位会错位。
        let limits = (0..slots.len()).map(|i| slots.i64(i)).collect::<Option<_>>()?;
        Some((package, limits))
    }

    fn stored_assists(state: &mut PlayerState) -> RuleResult<Option<Vec<Value>>> {
        match state.get(ASSIST_LIST) {
            None => Ok(None),
            Some(Value::Array(entries)) if entries.iter().all(|entry| {
                entry.is_null() || entry["charInstId"].as_i64().is_some_and(|id| id > 0)
            }) => Ok(Some(entries)),
            _ => Err(RuleError::bad_request("invalid stored friend assist list")),
        }
    }

    pub fn initialize_friend_assist_slots(
        state: &mut PlayerState,
        package: Option<&Package>,
    ) -> RuleResult<bool> {
        let Some((_, limits)) = assist_limits(package) else { return Ok(false) };
        let width = crate::meeting_board::completed_friend_assist_slots(state).min(limits.len());
        if width == 0 {
            return Ok(false);
        }
        let Ok(entries) = stored_assists(state) else { return Ok(false) };
        let mut entries = entries.unwrap_or_default();
        if entries.len() >= width {
            return Ok(false);
        }
        entries.resize(width, Value::Null);
        Ok(state.set_value(ASSIST_LIST, Value::Array(entries))?)
    }

    /// 客户端 FriendAssistState.OverrideCharSelect 同样按 FriendAssistRarityLimit 下标限制每槽星级。
    pub fn set_assist_char_list(
        state: &mut PlayerState,
        package: Option<&Package>,
        assist_char_list: &[Value],
    ) -> RuleResult<AssistOutcome> {
        let prior = stored_assists(state)?;
        let Some((package, rarity_limit)) = assist_limits(package) else {
            if prior.as_deref() == Some(assist_char_list) {
                return Ok(AssistOutcome { count: assist_char_list.iter().filter(|v| !v.is_null()).count() });
            }
            return Err(RuleError::internal("内容包缺少有效的助战栏位限制"));
        };
        if assist_char_list.len() > rarity_limit.len() {
            return Err(RuleError::bad_request(format!(
                "助战干员数量超过上限（{}）",
                rarity_limit.len()
            )));
        }
        let unlocked = crate::meeting_board::completed_friend_assist_slots(state).min(rarity_limit.len());
        let mut seen: HashSet<i64> = HashSet::with_capacity(assist_char_list.len());
        for (slot, entry) in assist_char_list.iter().enumerate() {
            // 原生列表按槽位读取；删除助战不能压缩后续槽位、绕过第一槽稀有度限制。
            if entry.is_null() {
                continue;
            }
            RuleError::reject_if(slot >= unlocked, "会客室尚未解锁该助战栏位")?;
            let object = entry.as_object().or_bad_request("助战干员条目必须是对象")?;
            let inst_id = object.field_i64("charInstId").or_bad_request("助战干员缺少 charInstId")?;
            let char = char_object(state, inst_id)
                .ok_or_else(|| RuleError::bad_request(format!("未知干员实例: {inst_id}")))?;
            let char_id = char.field_str("charId")
                .ok_or_else(|| RuleError::internal(format!("助战干员实例缺少 charId: {inst_id}")))?;
            if !seen.insert(inst_id) {
                return Err(RuleError::bad_request(format!("助战干员重复: {inst_id}")));
            }
            validate_assist_selection(state, package, object, &char, char_id)?;
            let limit = rarity_limit[slot];
            if limit >= 0 {
                let rarity = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                    .as_ref().and_then(character_rarity)
                    .ok_or_else(|| RuleError::internal(format!("助战干员缺少稀有度: {char_id}")))?;
                if rarity > limit {
                    return Err(RuleError::bad_request(format!(
                        "助战位 {} 的干员稀有度超过上限",
                        slot + 1
                    )));
                }
            }
        }
        let old = prior.as_deref().unwrap_or_default();
        if old.iter().skip(unlocked).any(|entry| {
            entry["charInstId"].as_i64().is_some_and(|id| seen.contains(&id))
        }) {
            return Err(RuleError::bad_request("duplicate friend assist selection"));
        }
        // 会客室降级时仅替换已解锁的前缀，保留其余槽位的原选择。
        let mut entries = assist_char_list[..assist_char_list.len().min(unlocked)].to_vec();
        entries.resize(unlocked, Value::Null);
        entries.extend(old.iter().skip(unlocked).cloned());
        if entries != old {
            state.set_value(ASSIST_LIST, Value::Array(entries))?;
            crate::mission_progress::on_set_assist_char_list(state, package)?;
        }
        Ok(AssistOutcome { count: seen.len() })
    }

    /// 不依赖干员当前在角色页选择的职业，按本次助战选项校验每个模板节点。
    fn validate_assist_selection(
        state: &mut PlayerState,
        package: &Package,
        selection: &Map<String, Value>,
        char: &Map<String, Value>,
        char_id: &str,
    ) -> RuleResult {
        let current_template = slot_string(selection, "currentTmpl")?;
        let saved_templates = char.field_object("tmpl");
        let requested_templates = match selection.get("tmpl") {
            None | Some(Value::Null) => None,
            Some(Value::Object(templates)) => Some(templates),
            _ => return Err(RuleError::bad_request("助战 tmpl 必须是对象或 null")),
        };
        if let Some(template) = current_template {
            if !template_unlocked(state, package, template) {
                return Err(RuleError::bad_request(format!(
                    "助战职业模板尚未解锁: {template}"
                )));
            }
            if !requested_templates.is_some_and(|templates| templates.contains_key(template)) {
                return Err(RuleError::bad_request("助战缺少当前职业的 tmpl 选项"));
            }
        }
        if let Some(templates) = requested_templates {
            let allowed = package
                .record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, char_id)
                .and_then(|record| record.list("TmplIds"));
            for (template, options) in templates {
                if !strings(allowed).any(|id| id == template) {
                    return Err(RuleError::bad_request(format!(
                        "助战职业模板不属于干员: {template}"
                    )));
                }
                let options = options.as_object().or_bad_request("助战职业选项必须是对象")?;
                let profile = saved_templates
                    .and_then(|saved| saved.get(template))
                    .and_then(Value::as_object)
                    .ok_or_else(|| RuleError::bad_request(format!("未拥有助战职业模板: {template}")))?;
                validate_assist_options(package, options, char, profile, char_id, template)?;
            }
        }
        // 模板请求不发送顶层技能/模组；普通请求默认使用基础职业（可能也保存在 tmpl[charId]）。
        if current_template.is_none() {
            let profile = saved_templates
                .and_then(|templates| templates.get(char_id))
                .and_then(Value::as_object)
                .unwrap_or(char);
            validate_assist_options(package, selection, char, profile, char_id, char_id)?;
        }
        Ok(())
    }

    fn validate_assist_options(
        package: &Package,
        options: &Map<String, Value>,
        char: &Map<String, Value>,
        profile: &Map<String, Value>,
        char_id: &str,
        template: &str,
    ) -> RuleResult {
        let skill_index = slot_skill_index(options)?;
        RuleError::reject_if(skill_index < -1, "助战技能下标无效")?;
        if skill_index >= 0 {
            let skill = profile.field_array("skills")
                .and_then(|skills| skills.get(skill_index as usize));
            RuleError::reject_if(!skill.is_some_and(|skill| skill.field_i64("unlock") == Some(1)), "助战技能不存在或尚未解锁")?;
            let definition = if template == char_id {
                package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
            } else {
                package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template)
            };
            let skill_definition = definition
                .and_then(|definition| definition.list("Skills"))
                .and_then(|skills| skills.table(skill_index as usize))
                .or_bad_request("助战技能不在干员内容定义中")?;
            let condition = skill_definition
                .table("InitialUnlockCond")
                .or_else(|| skill_definition.table("UnlockCond"));
            let required = (
                condition.and_then(|condition| condition.i64("Phase")).unwrap_or(0),
                condition.and_then(|condition| condition.i64("Level")).unwrap_or(1),
            );
            let current = (
                char.field_i64("evolvePhase").unwrap_or(0),
                char.field_i64("level").unwrap_or(1),
            );
            RuleError::reject_if(current < required, "助战技能尚未满足解锁条件")?;
        }
        if let Some(equip_id) = slot_string(options, "currentEquip")? {
            let equip = profile.get("equip").and_then(|equips| equips.get(equip_id));
            RuleError::reject_if(!equip.is_some_and(|equip| equip.field_i64("locked") == Some(0)), "助战模组未拥有或尚未解锁")?;
            let equip = package.record(UNIEQUIP_TABLE, "EquipDict", equip_id).or_bad_request("助战模组不存在")?;
            let equip_template = equip.nonempty_str("TmplId").unwrap_or(char_id);
            RuleError::reject_if(equip.str("CharId") != Some(char_id) || equip_template != template, "助战模组不属于所选干员职业")?;
        }
        Ok(())
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct MedalOutcome {
        pub medal_ids: Vec<String>,
    }

    pub fn set_card_show_medal(
        state: &mut PlayerState,
        package: Option<&Package>,
        board_type: &str,
        custom_index: &str,
        template_group: &str,
    ) -> RuleResult<MedalOutcome> {
        let (board, medal_ids) = resolve_medal_board(state, package, board_type, custom_index, template_group)?;
        state.set_value(&["social", "medalBoard"], board)?;
        Ok(MedalOutcome { medal_ids })
    }

    #[derive(Debug)]
    pub struct MedalBoardChoice {
        pub board_type: String,
        pub custom_index: String,
        pub template_group: String,
    }

    pub fn set_card_show_medals(
        state: &mut PlayerState,
        package: Option<&Package>,
        choices: &[MedalBoardChoice],
    ) -> RuleResult {
        let mut list = Vec::with_capacity(choices.len());
        let mut first = json!({ "type":"EMPTY", "custom":null, "template":"", "templateMedalList":[] });
        for (i, entry) in choices.iter().enumerate() {
            let (board, _) = resolve_medal_board(
                state, package, &entry.board_type, &entry.custom_index, &entry.template_group,
            )?;
            if i == 0 { first = board; }
            list.push(json!({
                "type": entry.board_type,
                "customIndex": if entry.board_type == "CUSTOM" { entry.custom_index.as_str() } else { "" },
                "templateGroupId": if entry.board_type == "TEMPLATE" { entry.template_group.as_str() } else { "" },
            }));
        }
        state.set_value(&["social", "medalBoardList"], Value::Array(list))?;
        state.set_value(&["social", "medalBoard"], first)?;
        Ok(())
    }

    /// 旧存档只有单套投影时，初始化新列表而不覆盖显式的空列表。
    pub(crate) fn legacy_medal_board_list(social: &Map<String, Value>) -> Vec<Value> {
        let Some(board) = social.field_object("medalBoard") else { return Vec::new() };
        let custom = board.get("customIndex").or_else(|| board.get("custom"))
            .and_then(Value::as_str).unwrap_or_default();
        let group = board.get("templateGroupId").or_else(|| board.get("template"))
            .and_then(Value::as_str).unwrap_or_default();
        match board.get("type") {
            Some(v) if (v.as_str() == Some("CUSTOM") || v.as_i64() == Some(1)) && !custom.is_empty() =>
                vec![json!({"type":"CUSTOM","customIndex":custom,"templateGroupId":""})],
            Some(v) if (v.as_str() == Some("TEMPLATE") || v.as_i64() == Some(2)) && !group.is_empty() =>
                vec![json!({"type":"TEMPLATE","customIndex":"","templateGroupId":group})],
            _ => Vec::new(),
        }
    }

    pub(crate) fn owned_template_medals(
        state: &mut PlayerState,
        package: &Package,
        template_group: &str,
    ) -> Option<Vec<String>> {
        let base = medal_group_medals(package, template_group)?;
        let mut ids = Vec::with_capacity(base.len());
        for medal_id in base {
            let advanced = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &medal_id)
                .and_then(|record| record.str("AdvancedMedal"))
                .filter(|id| !id.is_empty());
            if medal_owned(state, &medal_id) {
                ids.push(medal_id);
            }
            if let Some(id) = advanced.filter(|id| medal_owned(state, id)) {
                ids.push(id.to_owned());
            }
        }
        Some(ids)
    }

    fn resolve_medal_board(
        state: &mut PlayerState,
        package: Option<&Package>,
        board_type: &str,
        custom_index: &str,
        template_group: &str,
    ) -> RuleResult<(Value, Vec<String>)> {
        let (custom, template, medal_ids) = match board_type {
            "EMPTY" => (None, "", Vec::new()),
            "CUSTOM" => {
                validate_custom_medals(state, custom_index)?;
                (Some(custom_index), "", Vec::new())
            }
            "TEMPLATE" => {
                let package = package.or_internal("内容包未加载，无法校验勋章模板")?;
                let ids = owned_template_medals(state, package, template_group).ok_or_else(|| {
                    RuleError::bad_request(format!("未知名片勋章模板组: {template_group}"))
                })?;
                (None, template_group, ids)
            }
            _ => return Err(RuleError::bad_request(format!("未知名片勋章板类型: {board_type}"))),
        };
        let board = json!({
            "type": board_type, "custom": custom, "template": template, "templateMedalList": medal_ids,
        });
        Ok((board, medal_ids))
    }

    fn validate_custom_medals(state: &mut PlayerState, custom_index: &str) -> RuleResult {
        let layout = state
            .get(&["medal", "custom", "customs", custom_index]).or_bad_request("名片自定义勋章布局不存在")?;
        let entries = layout["layout"].as_array().or_bad_request("名片自定义勋章布局无效")?;
        for entry in entries {
            let id = entry["id"].as_str().filter(|id| !id.is_empty()).or_bad_request("名片自定义勋章 id 无效")?;
            if !medal_owned(state, id) {
                return Err(RuleError::bad_request(format!("未获得名片展示勋章: {id}")));
            }
        }
        Ok(())
    }

    fn medal_owned(state: &mut PlayerState, medal_id: &str) -> bool {
        // medal.medals 同时保存未完成进度，存在键不等于已经获得。
        state
            .get_i64(&["medal", "medals", medal_id, "fts"])
            .is_some_and(|ts| ts > 0)
    }

    /// 模板组名并不编码分组：如 Sandbox01/02 位于 rogueMedal，只按官方 GroupId 查找。
    pub(crate) fn medal_group_medals(package: &Package, template_group: &str) -> Option<Vec<String>> {
        let root = package.root_record(MEDAL_TABLE, MEDAL_ROOT_CLASS)?;
        let group = root.records("MedalTypeData")
            .filter_map(|entry| entry.table("Value"))
            .flat_map(|value| value.records("GroupData"))
            .find(|group| group.str("GroupId") == Some(template_group))?;
        let ids = group.list("MedalId")?;
        Some(strings(Some(ids)).map(str::to_owned).collect())
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct SocialPointOutcome {
        pub point: i64,
    }

    pub fn receive_social_point(
        state: &mut PlayerState,
        package: Option<&Package>,
    ) -> RuleResult<SocialPointOutcome> {
        let Some(Value::Object(mut reward)) = state.get(&["social", "yesterdayReward"]) else {
            return Ok(SocialPointOutcome::default());
        };
        if reward.get("canReceive") != Some(&Value::Bool(true)) {
            return Ok(SocialPointOutcome::default());
        }
        let mut point = 0_i64;
        for key in ["assistAmount", "comfortAmount"] {
            let amount = reward.insert(key.into(), json!(0)).and_then(|value| value.as_i64()).unwrap_or(0);
            point = point.saturating_add(amount.max(0));
        }
        reward.insert("canReceive".into(), json!(false));
        state.set_value(&["social", "yesterdayReward"], Value::Object(reward))?;
        if point > 0 {
            dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, point)?;
            // ReceiveSocialPoint 只统计领取昨日信用，不统计其他信用来源。
            if let Some(package) = package {
                dtnext_rules_core::mission::on_receive_social_point(state, package, point)?;
            }
        }
        Ok(SocialPointOutcome { point })
    }
}

pub(crate) mod social_events {
    use dtnext_rules_core::prelude::*;
    use crate::{
        ext::{ext_get, ext_remove, ext_set},
        RuleError,
    };

    pub(crate) fn text<'a>(v: &'a Value, k: &str) -> RuleResult<&'a str> {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RuleError::bad_request(format!("缺少社交字段: {k}")))
    }
    pub(crate) fn queue(
        state: &mut PlayerState,
        id: &str,
        target: &str,
        kind: &str,
        now: i64,
        payload: Value,
    ) -> RuleResult {
        ext_set(
            state,
            &["socialOutbox", id],
            json!({"id":id,"target":target,"kind":kind,"ts":now,"payload":payload}),
        )?;
        Ok(())
    }
    pub(crate) fn prune_board_receipts(state: &mut PlayerState, now: i64) -> RuleResult {
        let current_day = crate::reset::game_day_key(now);
        if ext_get(state,&["meetingBoard","receiptPruneDay"]).and_then(|v| v.as_i64()) != Some(current_day) {
            if let Some(Value::Object(mut receipts)) = ext_get(state,&["socialReceipts"]) {
                receipts.retain(|id,logged| {
                    if !id.starts_with("board-visit:") && !id.starts_with("board-emoji:") { return true; }
                    logged.as_i64().is_none_or(|at| crate::reset::game_week_key(at) >= crate::reset::game_week_key(now).saturating_sub(1))
                });
                ext_set(state,&["socialReceipts"],Value::Object(receipts))?;
            }
            ext_set(state,&["meetingBoard","receiptPruneDay"],json!(current_day))?;
        }
        Ok(())
    }

    pub(crate) fn apply_sender(
        state: &mut PlayerState,
        package: &Package,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> RuleResult<Value> {
        if matches!(action, "gift" | "visit") {
            crate::social_credit::refresh_daily(state, package, now)?;
        }
        match action {
            "ack" => {
                let id = text(args, "id")?;
                ext_remove(state, &["socialOutbox", id])?;
                Ok(Value::Null)
            }
            "gift" => {
                let target = text(args, "target")?;
                RuleError::reject_if(target == uid, "不能向自己赠送线索")?;
                crate::credit_shop::settle_daily_carryover(state, package, now)?;
                if crate::accrue::building_clock(state).is_some() {
                    crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
                }
                state.set_value(&["status", "uid"], json!(uid))?;
                let constants = crate::clue::load_clue_constants(package)?;
                let manual = args["manual"].as_bool().or_bad_request("缺少线索赠送方式")?;
                let id = match args.field_str("clueId")
                    .filter(|s| !s.is_empty())
                {
                    Some(id) => id.to_string(),
                    None if !manual => crate::clue::first_giftable_clue_id(state, now)
                        .or_bad_request("没有可赠送线索")?,
                    None => return Err(RuleError::bad_request("未选择赠送线索")),
                };
                let sender_uid = uid
                    .parse::<i32>().ok().filter(|uid| *uid > 0).or_bad_request("线索赠送者不符合原生账号类型")?;
                let mut gift = crate::clue::prepare_clue_gift(
                    state,
                    &constants,
                    Some(package),
                    &id,
                    target,
                    now,
                    manual,
                )?;
                gift["uid"] = json!(sender_uid);
                gift["name"] = json!(state.get_str(&["status", "nickName"]).unwrap_or_default());
                gift["nickNum"] = match state.get(&["status", "nickNumber"]) {
                    Some(Value::String(number)) => json!(number),
                    Some(Value::Number(number)) => json!(number.to_string()),
                    _ => json!(""),
                };
                let event = format!("clue:{uid}:{target}:{id}");
                // 玩家各自生成的裸 id 可能相同；接收盒 id 必须在跨玩家投递后仍唯一且稳定。
                gift["id"] = json!(event);
                queue(state, &event, target, "clue", now, gift)?;
                Ok(json!({"id":event}))
            }
            "visit" => {
                let target = text(args, "target")?;
                let share = args["share"].as_i64().or_bad_request("缺少线索交流时间")?;
                let earlier = args["previousShareVisit"].as_i64().or_bad_request("缺少上次拜访时间")?;
                let awarded = crate::meeting_board::credit_active_share_visit(
                    state, package, now, target, share, earlier,
                )?;
                ext_set(
                    state,
                    &["socialRelations", "lastVisits", target],
                    json!(now),
                )?;
                let card = crate::meeting_board::visitor_card(state, uid);
                let event = format!("board-visit:{uid}:{target}:{now}");
                queue(
                    state,
                    &event,
                    target,
                    "visit",
                    now,
                    json!({"uid":uid,"share":share,"boardCard": card}),
                )?;
                Ok(json!({"id":event,"awarded":awarded}))
            }
            "boardEmoji" => {
                let target = text(args, "target")?;
                let emoji = text(args, "emoji")?;
                if let Some(required) = args["unlockItems"].as_array().filter(|items| !items.is_empty()) {
                    let owned = state.get(&["emoticon","unlockTheme"]).unwrap_or(Value::Null);
                    if !owned.as_array().is_some_and(|owned| required.iter().any(|item| owned.contains(item))) {
                        return Err(RuleError::bad_request("表情套组尚未解锁"));
                    }
                }
                let last_visit = ext_get(state, &["socialRelations","lastVisits",target]).and_then(|v|v.as_i64());
                if last_visit.is_none_or(|v| v > now || crate::reset::game_week_key(v) != crate::reset::game_week_key(now)) {
                    return Err(RuleError::bad_request("请先拜访该好友的会客室"));
                }
                let path = ["meetingBoard","nextEmoji",target];
                let next = ext_get(state,&path).and_then(|v| v.as_i64()).unwrap_or(0);
                if now < next { return Ok(json!({"nextTs":next})); }
                let next = now.saturating_add(crate::meeting_board::emote_time(package)?);
                let id = format!("board-emoji:{uid}:{target}:{now}");
                queue(state,&id,target,"boardEmoji",now,json!({"uid":uid,"emoji":emoji}))?;
                ext_set(state,&path,json!(next))?;
                Ok(json!({"nextTs":next}))
            }
            "assist" => {
                let event = text(args, "event")?;
                crate::social_credit::record_assist_use(state, package, now, event)?;
                ext_set(state, &["socialAssistLastBattle"], json!(event))?;
                if let Some(target) = args.field_str("target")
                    .filter(|s| !s.is_empty() && *s != uid)
                {
                    queue(
                        state,
                        &format!("assist:{uid}:{event}"),
                        target,
                        "assist",
                        now,
                        json!({"event":format!("{uid}:{event}")}),
                    )?;
                }
                Ok(Value::Null)
            }
            "assistBind" => {
                let battle = text(args, "battleId")?;
                ext_set(state, &["socialAssist", battle], args.clone())?;
                Ok(Value::Null)
            }
            _ => Err(RuleError::bad_request("未知社交命令")),
        }
    }
}

pub mod building_events {
    use dtnext_rules_core::tables::{CLUE_ROOT_CLASS, CLUE_TABLE};
    use crate::ext::{ext_get, ext_get_i64, ext_set};
    use dtnext_rules_core::prelude::*;

    pub fn apply(
        state: &mut PlayerState,
        package: &Package,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> RuleResult<Option<Value>> {
        match action {
            "buildingVisitors" => Ok(Some(crate::meeting_board::building_visitors(state, now))),
            "startShare" => {
                crate::credit_shop::settle_daily_carryover(state, package, now)?;
                crate::social_credit::refresh_daily(state, package, now)?;
                crate::meeting_board::start_info_share_session(state, package, now)?;
                Ok(Some(Value::Null))
            }
            "shareReward" => {
                let share = args.field_i64("share").or_bad_request("缺少情报分享会话")?;
                crate::credit_shop::settle_daily_carryover(state, package, now)?;
                crate::social_credit::refresh_daily(state, package, now)?;
                let claimed = crate::meeting_board::claim_info_share_reward(state, package, now, share)?;
                Ok(Some(json!({"claimed":claimed})))
            }
            "receive" if args.field_str("kind") == Some("visit") => {
                receive_visit(state, package, uid, now, args)?;
                Ok(Some(Value::Null))
            }
            _ => Ok(None),
        }
    }

    fn receive_visit(
        state: &mut PlayerState,
        package: &Package,
        uid: &str,
        now: i64,
        event: &Value,
    ) -> RuleResult {
        let id = event.field_str("id").filter(|id| !id.is_empty())
            .or_bad_request("缺少访问事件标识")?;
        if ext_get(state, &["socialReceipts", id]).is_some() {
            return Ok(());
        }
        let payload = event.get("payload").unwrap_or(&Value::Null);
        let visitor = payload.field_str("uid")
            .filter(|visitor| !visitor.is_empty() && *visitor != uid).or_bad_request("访问者无效")?;
        let ts = event.field_i64("ts")
            .filter(|ts| *ts > 0 && *ts <= now).or_bad_request("访问时间无效")?;
        if let Some(card) = payload.get("boardCard") {
            if crate::reset::game_week_key(ts) < crate::reset::game_week_key(now).saturating_sub(1) {
                return Ok(());
            }
            crate::account::social_events::prune_board_receipts(state, now)?;
            crate::meeting_board::record_board_visit(state, package, now, ts, visitor, card)?;
        }
        crate::social_credit::refresh_daily(state, package, now)?;
        let previous = ext_get_i64(state, &["socialRelations", "visitors", visitor]).unwrap_or(0);
        ext_set(state, &["socialRelations", "visitors", visitor], json!(previous.max(ts)))?;
        if let Some(slot) = state.object_keys(&["building", "rooms", "MEETING"])
            .and_then(|slots| slots.into_iter().next())
        {
            let share = state.get_i64_or_zero(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]);
            let duration = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS)
                .and_then(|root| root.i64("CommunicationDuration"))
                .filter(|value| *value > 0);
            // 原始访问时刻决定会话归属；迟到投递不计入后续新分享。
            if share > 0 && ts < share && duration.is_some_and(|seconds| ts >= share.saturating_sub(seconds))
                && payload.field_i64("share") == Some(share)
            {
                if ext_get_i64(state, &["socialRelations", "shareVisitors", "share"]) != Some(share) {
                    ext_set(state, &["socialRelations", "shareVisitors"], json!({"share":share,"visitors":{}}))?;
                }
                let previous = ext_get_i64(state, &["socialRelations", "shareVisitors", "visitors", visitor]).unwrap_or(0);
                ext_set(state, &["socialRelations", "shareVisitors", "visitors", visitor], json!(previous.max(ts)))?;
                let mut visitors = state.get(&["building", "rooms", "MEETING", &slot, "visitedUser"])
                    .and_then(|value| value.as_array().cloned()).unwrap_or_default();
                if !visitors.iter().any(|value| value.as_str() == Some(visitor)) {
                    visitors.push(json!(visitor));
                    state.set_value(&["building", "rooms", "MEETING", &slot, "visitedUser"], Value::Array(visitors))?;
                }
            }
        }
        ext_set(state, &["socialReceipts", id], json!(ts))?;
        Ok(())
    }
}
