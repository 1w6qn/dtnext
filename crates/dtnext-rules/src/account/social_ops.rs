use std::collections::HashSet;

use dtnext_data::record::strings;
use dtnext_data::Package;
use dtnext_rules_core::character::{
    char_object, template_unlocked, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE,
    GAME_DATA_CLASS, GAME_DATA_TABLE, PATCH_CHARS_CONTAINER, PATCH_INFOS_CONTAINER,
};
use dtnext_rules_core::squad::{slot_skill_index, slot_string};
use dtnext_rules_core::tables::{MEDAL_CONTAINER, UNIEQUIP_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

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

fn stored_assists(state: &mut PlayerState) -> Result<Option<Vec<Value>>, RuleError> {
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
) -> Result<bool, RuleError> {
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
) -> Result<AssistOutcome, RuleError> {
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
        if slot >= unlocked {
            return Err(RuleError::bad_request("会客室尚未解锁该助战栏位"));
        }
        let Some(object) = entry.as_object() else {
            return Err(RuleError::bad_request("助战干员条目必须是对象"));
        };
        let Some(inst_id) = object.get("charInstId").and_then(Value::as_i64) else {
            return Err(RuleError::bad_request("助战干员缺少 charInstId"));
        };
        let char = char_object(state, inst_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知干员实例: {inst_id}")))?;
        let char_id = char
            .get("charId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::internal(format!("助战干员实例缺少 charId: {inst_id}")))?;
        if !seen.insert(inst_id) {
            return Err(RuleError::bad_request(format!("助战干员重复: {inst_id}")));
        }
        validate_assist_selection(state, package, object, &char, char_id)?;
        let limit = rarity_limit[slot];
        if limit >= 0 {
            let rarity = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                .and_then(|record| record.i64("Rarity"))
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
) -> Result<(), RuleError> {
    let current_template = slot_string(selection, "currentTmpl")?;
    let saved_templates = char.get("tmpl").and_then(Value::as_object);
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
            let options = options
                .as_object()
                .ok_or_else(|| RuleError::bad_request("助战职业选项必须是对象"))?;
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
) -> Result<(), RuleError> {
    let skill_index = slot_skill_index(options)?;
    if skill_index < -1 {
        return Err(RuleError::bad_request("助战技能下标无效"));
    }
    if skill_index >= 0 {
        let skill = profile
            .get("skills")
            .and_then(Value::as_array)
            .and_then(|skills| skills.get(skill_index as usize));
        if !skill.is_some_and(|skill| skill.get("unlock").and_then(Value::as_i64) == Some(1)) {
            return Err(RuleError::bad_request("助战技能不存在或尚未解锁"));
        }
        let definition = if template == char_id {
            package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        } else {
            package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template)
        };
        let skill_definition = definition
            .and_then(|definition| definition.list("Skills"))
            .and_then(|skills| skills.table(skill_index as usize))
            .ok_or_else(|| RuleError::bad_request("助战技能不在干员内容定义中"))?;
        let condition = skill_definition
            .table("InitialUnlockCond")
            .or_else(|| skill_definition.table("UnlockCond"));
        let required = (
            condition.and_then(|condition| condition.i64("Phase")).unwrap_or(0),
            condition.and_then(|condition| condition.i64("Level")).unwrap_or(1),
        );
        let current = (
            char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0),
            char.get("level").and_then(Value::as_i64).unwrap_or(1),
        );
        if current < required {
            return Err(RuleError::bad_request("助战技能尚未满足解锁条件"));
        }
    }
    if let Some(equip_id) = slot_string(options, "currentEquip")? {
        let equip = profile.get("equip").and_then(|equips| equips.get(equip_id));
        if !equip.is_some_and(|equip| equip.get("locked").and_then(Value::as_i64) == Some(0)) {
            return Err(RuleError::bad_request("助战模组未拥有或尚未解锁"));
        }
        let equip = package
            .record(UNIEQUIP_TABLE, "EquipDict", equip_id)
            .ok_or_else(|| RuleError::bad_request("助战模组不存在"))?;
        let equip_template = equip.str("TmplId").filter(|id| !id.is_empty()).unwrap_or(char_id);
        if equip.str("CharId") != Some(char_id) || equip_template != template {
            return Err(RuleError::bad_request("助战模组不属于所选干员职业"));
        }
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
) -> Result<MedalOutcome, RuleError> {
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
) -> Result<(), RuleError> {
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
    let Some(board) = social.get("medalBoard").and_then(Value::as_object) else { return Vec::new() };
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
) -> Result<(Value, Vec<String>), RuleError> {
    let (custom, template, medal_ids) = match board_type {
        "EMPTY" => (None, "", Vec::new()),
        "CUSTOM" => {
            validate_custom_medals(state, custom_index)?;
            (Some(custom_index), "", Vec::new())
        }
        "TEMPLATE" => {
            let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验勋章模板"))?;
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

fn validate_custom_medals(state: &mut PlayerState, custom_index: &str) -> Result<(), RuleError> {
    let layout = state
        .get(&["medal", "custom", "customs", custom_index])
        .ok_or_else(|| RuleError::bad_request("名片自定义勋章布局不存在"))?;
    let entries = layout["layout"]
        .as_array()
        .ok_or_else(|| RuleError::bad_request("名片自定义勋章布局无效"))?;
    for entry in entries {
        let id = entry["id"].as_str().filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("名片自定义勋章 id 无效"))?;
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
) -> Result<SocialPointOutcome, RuleError> {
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
