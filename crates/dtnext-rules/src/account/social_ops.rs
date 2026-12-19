//! 助战干员、名片勋章板与昨日信用领取。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_rules_core::character::{
    assist_rarity_limit, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE,
    PATCH_CHARS_CONTAINER, PATCH_INFOS_CONTAINER,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::account_events::AccountProgress;
use crate::RuleError;

/// 名片勋章板模板表与根类（medal_table 顶层是 MedalData：MedalList + MedalTypeData）。
pub use dtnext_rules_core::tables::{MEDAL_TABLE, MEDAL_CLASS as MEDAL_ROOT_CLASS};

/// 名片勋章板允许的类型（客户端 NameCardMedalType）。
const MEDAL_BOARD_TYPES: [&str; 3] = ["EMPTY", "CUSTOM", "TEMPLATE"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssistOutcome {
    pub count: usize,
}

/// Fill only missing positions already unlocked by a completed meeting room.
pub fn initialize_friend_assist_slots(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<bool, RuleError> {
    let Some(width) = friend_assist_write_width(state, package) else { return Ok(false) };
    if width == 0 {
        return Ok(false);
    }
    const PATH: &[&str] = &["social", "assistCharList"];
    if state.get(&["social"]).is_some_and(|v| !v.is_object()) {
        return Ok(false);
    }
    let mut entries = match state.get(PATH) {
        None => Vec::new(),
        Some(Value::Array(entries)) if entries.iter().all(|v| {
            v.is_null() || v.get("charInstId").and_then(Value::as_i64).is_some_and(|id| id > 0)
        }) => entries,
        _ => return Ok(false),
    };
    if entries.len() >= width {
        return Ok(false);
    }
    entries.resize(width, Value::Null);
    Ok(state.set_value(PATH, Value::Array(entries))?)
}

fn friend_assist_write_width(state: &mut PlayerState, package: Option<&Package>) -> Option<usize> {
    let Some(slots) = package
        .and_then(|p| p.root_record(dtnext_rules_core::character::GAME_DATA_TABLE, dtnext_rules_core::character::GAME_DATA_CLASS))
        .and_then(|root| root.list("FriendAssistRarityLimit"))
    else { return None };
    if slots.len() == 0 || (0..slots.len()).any(|i| slots.i64(i).is_none()) {
        return None;
    }
    Some(crate::meeting_board::completed_friend_assist_slots(state).min(slots.len()))
}

/// 客户端 FriendAssistState.OverrideCharSelect 同样按 FriendAssistRarityLimit 下标限制每槽星级。
pub fn set_assist_char_list(
    state: &mut PlayerState,
    package: Option<&Package>,
    assist_char_list: &[Value],
) -> Result<AssistOutcome, RuleError> {
    let rarity_limit = assist_rarity_limit(package);
    tracing::debug!(
        "assist rarity limit from gamedata_const: {:?}",
        rarity_limit
    );
    if assist_char_list.len() > rarity_limit.len() {
        return Err(RuleError::bad_request(format!(
            "助战干员数量超过上限（{}）",
            rarity_limit.len()
        )));
    }
    let path = &["social", "assistCharList"];
    let prior = state.get(path);
    if state.get(&["social"]).is_some_and(|v| !v.is_object())
        || prior.as_ref().is_some_and(|v| !v.as_array().is_some_and(|entries| {
            entries.iter().all(|entry| entry.is_null() || entry.get("charInstId")
                .and_then(Value::as_i64).is_some_and(|id| id > 0))
        }))
    {
        return Err(RuleError::bad_request("invalid stored friend assist list"));
    }
    let Some(unlocked) = friend_assist_write_width(state, package) else {
        if prior.as_ref().and_then(Value::as_array).is_some_and(|old| old == assist_char_list) {
            return Ok(AssistOutcome { count: assist_char_list.iter().filter(|v| !v.is_null()).count() });
        }
        return Err(RuleError::bad_request("missing friend assist slot resource data"));
    };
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
        let key = inst_id.to_string();
        let Some(Value::Object(char)) = state.get(&["troop", "chars", key.as_str()]) else {
            return Err(RuleError::bad_request(format!("未知干员实例: {inst_id}")));
        };
        let char_id = char
            .get("charId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::bad_request(format!("未知干员实例: {inst_id}")))?;
        if !seen.insert(inst_id) {
            return Err(RuleError::bad_request(format!("助战干员重复: {inst_id}")));
        }
        if i32::try_from(inst_id).is_err() {
            return Err(RuleError::bad_request("charInstId 超出客户端整数范围"));
        }
        validate_assist_selection(state, package, object, &char, char_id)?;
        let limit = rarity_limit[slot];
        if limit >= 0 {
            if let Some(package) = package {
                let rarity = char_rarity_index(package, char_id);
                if rarity > limit {
                    return Err(RuleError::bad_request(format!(
                        "助战位 {} 的干员稀有度超过上限",
                        slot + 1
                    )));
                }
            }
        }
    }
    let old = prior.as_ref().and_then(Value::as_array);
    if old.into_iter().flatten().skip(unlocked).any(|entry| {
        entry.get("charInstId").and_then(Value::as_i64).is_some_and(|id| seen.contains(&id))
    }) {
        return Err(RuleError::bad_request("duplicate friend assist selection"));
    }
    let width = unlocked.max(old.map_or(0, Vec::len));
    let entries = (0..width).map(|i| {
        if i < unlocked {
            assist_char_list.get(i).cloned().unwrap_or(Value::Null)
        } else {
            old.and_then(|v| v.get(i)).cloned().unwrap_or(Value::Null)
        }
    }).collect::<Vec<_>>();
    let next = Value::Array(entries);
    if prior.as_ref() == Some(&next) || (prior.is_none() && width == 0) {
        return Ok(AssistOutcome { count: seen.len() });
    }
    state.set_value(path, next)?;
    if let Some(package) = package {
        state.assist_list_changed(package)?;
    }
    Ok(AssistOutcome { count: seen.len() })
}

fn optional_selection_text<'a>(
    selection: &'a Map<String, Value>,
    field: &str,
) -> Result<Option<&'a str>, RuleError> {
    match selection.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok((!value.is_empty()).then_some(value.as_str())),
        _ => Err(RuleError::bad_request(format!(
            "{field} 必须是字符串或 null"
        ))),
    }
}

/// 不依赖干员当前在角色页选择的职业，按本次助战选项校验每个模板节点。
fn validate_assist_selection(
    state: &mut PlayerState,
    package: Option<&Package>,
    selection: &Map<String, Value>,
    char: &Map<String, Value>,
    char_id: &str,
) -> Result<(), RuleError> {
    let current_template = optional_selection_text(selection, "currentTmpl")?;
    let saved_templates = char.get("tmpl").and_then(Value::as_object);
    let requested_templates = match selection.get("tmpl") {
        None | Some(Value::Null) => None,
        Some(Value::Object(templates)) => Some(templates),
        _ => return Err(RuleError::bad_request("助战 tmpl 必须是对象或 null")),
    };
    let validate_template = |template: &str| -> Result<(), RuleError> {
        if let Some(package) = package {
            let legal = package
                .record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, char_id)
                .and_then(|record| record.list("TmplIds"))
                .is_some_and(|ids| (0..ids.len()).any(|index| ids.str(index) == Some(template)));
            if !legal {
                return Err(RuleError::bad_request(format!(
                    "助战职业模板不属于干员: {template}"
                )));
            }
        }
        if !saved_templates
            .is_some_and(|templates| templates.get(template).is_some_and(Value::is_object))
        {
            return Err(RuleError::bad_request(format!(
                "未拥有助战职业模板: {template}"
            )));
        }
        Ok(())
    };
    if let Some(template) = current_template {
        validate_template(template)?;
        if let Some(package) = package {
            if !dtnext_rules_core::character::template_unlocked(state, package, template) {
                return Err(RuleError::bad_request(format!(
                    "助战职业模板尚未解锁: {template}"
                )));
            }
        }
        if !requested_templates.is_some_and(|templates| templates.contains_key(template)) {
            return Err(RuleError::bad_request("助战缺少当前职业的 tmpl 选项"));
        }
    }
    if let Some(templates) = requested_templates {
        for (template, options) in templates {
            validate_template(template)?;
            let options = options
                .as_object()
                .ok_or_else(|| RuleError::bad_request("助战职业选项必须是对象"))?;
            let profile = saved_templates
                .and_then(|saved| saved.get(template))
                .and_then(Value::as_object)
                .ok_or_else(|| RuleError::bad_request("助战职业记录不存在"))?;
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
    package: Option<&Package>,
    options: &Map<String, Value>,
    char: &Map<String, Value>,
    profile: &Map<String, Value>,
    char_id: &str,
    template: &str,
) -> Result<(), RuleError> {
    // 原生 int 字段省略时默认 0；-1 沿用客户端“未选择技能”的哨兵值。
    let skill_index = match options.get("skillIndex") {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|index| i32::try_from(*index).is_ok())
            .ok_or_else(|| RuleError::bad_request("助战 skillIndex 必须是客户端整数"))?,
    };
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
        if let Some(package) = package {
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
                condition
                    .and_then(|condition| condition.i64("Phase"))
                    .unwrap_or(0),
                condition
                    .and_then(|condition| condition.i64("Level"))
                    .unwrap_or(1),
            );
            let current = (
                char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0),
                char.get("level").and_then(Value::as_i64).unwrap_or(1),
            );
            if current < required {
                return Err(RuleError::bad_request("助战技能尚未满足解锁条件"));
            }
        }
    }
    if let Some(equip_id) = optional_selection_text(options, "currentEquip")? {
        let equip = profile.get("equip").and_then(|equips| equips.get(equip_id));
        if !equip.is_some_and(|equip| equip.get("locked").and_then(Value::as_i64) == Some(0)) {
            return Err(RuleError::bad_request("助战模组未拥有或尚未解锁"));
        }
        if let Some(package) = package {
            let equip = package
                .record(UNIEQUIP_TABLE, "EquipDict", equip_id)
                .ok_or_else(|| RuleError::bad_request("助战模组不存在"))?;
            let equip_template = equip
                .str("TmplId")
                .filter(|id| !id.is_empty())
                .unwrap_or(char_id);
            if equip.str("CharId") != Some(char_id) || equip_template != template {
                return Err(RuleError::bad_request("助战模组不属于所选干员职业"));
            }
        }
    }
    Ok(())
}

/// 干员稀有度索引（character_table.Rarity 枚举：TIER_1 = 0 … TIER_6 = 5）。
fn char_rarity_index(package: &Package, char_id: &str) -> i64 {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|record| record.i64("Rarity"))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MedalOutcome {
    /// 写入后的模板勋章列表（EMPTY/CUSTOM 为空）。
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

/// 先校验全部展示项，再写列表和旧面板的首项投影。
pub fn set_card_show_medals(
    state: &mut PlayerState,
    package: Option<&Package>,
    choices: &[MedalBoardChoice],
) -> Result<(), RuleError> {
    // 限制工作量，不把这个服务端边界视为客户端的 UI 上限。
    if choices.len() > 32 {
        return Err(RuleError::bad_request("名片勋章展示项过多"));
    }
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
    let base = medal_group_medals(package, template_group, false)?;
    let mut ids = expand_advanced_medals(package, &base);
    ids.retain(|id| medal_owned(state, id));
    Some(ids)
}

fn resolve_medal_board(
    state: &mut PlayerState,
    package: Option<&Package>,
    board_type: &str,
    custom_index: &str,
    template_group: &str,
) -> Result<(Value, Vec<String>), RuleError> {
    if !MEDAL_BOARD_TYPES.contains(&board_type) {
        return Err(RuleError::bad_request(format!(
            "未知名片勋章板类型: {board_type}"
        )));
    }
    let mut medal_ids = Vec::new();
    if board_type == "CUSTOM" {
        let saved = state
            .get(&["medal", "custom", "customs", custom_index])
            .ok_or_else(|| RuleError::bad_request("名片自定义勋章布局不存在"))?;
        // 兼容旧档把布局保存为 JSON 字符串的情况，不把无效布局静默转换为空布局。
        let layout = match saved {
            Value::String(text) => dtnext_json::from_str::<Value>(&text)
                .map_err(|_| RuleError::bad_request("名片自定义勋章布局无效"))?,
            value => value,
        };
        let entries = layout
            .get("layout")
            .and_then(Value::as_array)
            .ok_or_else(|| RuleError::bad_request("名片自定义勋章布局无效"))?;
        for entry in entries {
            let id = entry
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::bad_request("名片自定义勋章 id 无效"))?;
            if !medal_owned(state, id) {
                return Err(RuleError::bad_request(format!("未获得名片展示勋章: {id}")));
            }
        }
    }
    if board_type == "TEMPLATE" {
        let package =
            package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验勋章模板"))?;
        medal_ids = owned_template_medals(state, package, template_group).ok_or_else(|| {
            RuleError::bad_request(format!("未知名片勋章模板组: {template_group}"))
        })?;
    }
    let board = if board_type == "CUSTOM" {
        json!({
            "type": board_type,
            "custom": custom_index,
            "template": "",
            "templateMedalList": [],
        })
    } else if board_type == "TEMPLATE" {
        json!({
            "type": board_type,
            "custom": Value::Null,
            "template": template_group,
            "templateMedalList": medal_ids,
        })
    } else {
        json!({
            "type": board_type,
            "custom": Value::Null,
            "template": "",
            "templateMedalList": [],
        })
    };
    Ok((board, medal_ids))
}

fn medal_owned(state: &mut PlayerState, medal_id: &str) -> bool {
    // medal.medals 同时保存未完成进度，存在键不等于已经获得。
    state
        .get_i64(&["medal", "medals", medal_id, "fts"])
        .is_some_and(|ts| ts > 0)
}

/// 模板组名并不编码分组：如 Sandbox01/02 位于 rogueMedal，只按官方 GroupId 查找。
pub(crate) fn medal_group_medals(
    package: &Package,
    template_group: &str,
    legacy: bool,
) -> Option<Vec<String>> {
    let group_id = if template_group.contains("Activity") {
        "activityMedal"
    } else if template_group.contains("Rogue") {
        "rogueMedal"
    } else {
        ""
    };
    let root = package.root_record(MEDAL_TABLE, MEDAL_ROOT_CLASS)?;
    let types = root.list("MedalTypeData")?;
    for index in 0..types.len() {
        let Some(entry) = types.table(index) else {
            continue;
        };
        if legacy && entry.str("Key") != Some(group_id) {
            continue;
        }
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(groups) = value.list("GroupData") else {
            continue;
        };
        for group_index in 0..groups.len() {
            let Some(group) = groups.table(group_index) else {
                continue;
            };
            if group.str("GroupId") != Some(template_group) {
                continue;
            }
            let Some(list) = group.list("MedalId") else {
                return None;
            };
            let mut out = Vec::with_capacity(list.len());
            for medal_index in 0..list.len() {
                if let Some(medal_id) = list.str(medal_index) {
                    out.push(medal_id.to_string());
                }
            }
            return Some(out);
        }
    }
    None
}

/// 模板组勋章 + 每个勋章对应的进阶勋章（MedalList[medalId].AdvancedMedal）。
fn expand_advanced_medals(package: &Package, base: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(base.len() + 8);
    for medal_id in base {
        out.push(medal_id.clone());
        if let Some(record) = package.record(MEDAL_TABLE, "MedalList", medal_id) {
            if let Some(advanced) = record.str("AdvancedMedal") {
                if !advanced.is_empty() {
                    out.push(advanced.to_string());
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SocialPointOutcome {
    /// 本次实际入账的信用点数（0 = 无可领）。
    pub point: i64,
}

pub fn receive_social_point(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<SocialPointOutcome, RuleError> {
    receive_social_point_inner(state, package, true)
}

fn receive_social_point_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    native_boolean: bool,
) -> Result<SocialPointOutcome, RuleError> {
    let mut reward = match state.get(&["social", "yesterdayReward"]) {
        Some(Value::Object(object)) => Value::Object(object),
        _ => return Ok(SocialPointOutcome::default()),
    };
    let flag = reward.get("canReceive");
    // PlayerSocialReward.canReceive 是 bool；旧存档以 0/1 保存，读取时兼容两种形式。
    let can_receive = if native_boolean {
        flag.and_then(Value::as_bool)
            .unwrap_or_else(|| flag.and_then(Value::as_i64).unwrap_or(0) != 0)
    } else {
        flag.and_then(Value::as_i64).unwrap_or(0) != 0
    };
    if !can_receive {
        return Ok(SocialPointOutcome::default());
    }
    let assist = reward
        .get("assistAmount")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let comfort = reward
        .get("comfortAmount")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let point = assist.max(0).saturating_add(comfort.max(0));
    if let Some(object) = reward.as_object_mut() {
        object.insert("assistAmount".to_string(), json!(0));
        object.insert("comfortAmount".to_string(), json!(0));
        object.insert(
            "canReceive".to_string(),
            if native_boolean {
                json!(false)
            } else {
                json!(0)
            },
        );
    }
    state.set_value(&["social", "yesterdayReward"], reward)?;
    if point > 0 {
        dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, point)?;
        // ReceiveSocialPoint 只统计领取昨日信用，不统计其他信用来源。
        if let Some(package) = package {
            dtnext_rules_core::mission::on_receive_social_point(state, package, point)?;
        }
    }
    Ok(SocialPointOutcome { point })
}


#[cfg(test)]
#[test]
#[ignore = "requires the current installed resource package"]
fn friend_assist_empty_width_tracks_completed_meeting() {
    let path = std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap();
    let pkg = Package::open_tables(path, &[dtnext_rules_core::character::GAME_DATA_TABLE]).unwrap();
    let package = Some(&pkg);
    assert_eq!(assist_rarity_limit(package), [4,-1,-1]);
    const PATH: &[&str] = &["social","assistCharList"];
    let existing = json!({"charInstId":7,"skillIndex":0});
    for level in 0..=3i64 {
        let mut state = PlayerState::default_minimal();
        state.set_value(&["social"], json!({"assistCharList":[],"unrelated":17})).unwrap();
        state.set_value(&["building","roomSlots","slot"], json!({"roomId":"MEETING","level":level+1,"state":1})).unwrap();
        assert!(!initialize_friend_assist_slots(&mut state, None).unwrap());
        assert_eq!(state.get(PATH), Some(json!([])));
        assert_eq!(initialize_friend_assist_slots(&mut state, package).unwrap(), level > 0);
        assert_eq!(state.get(PATH), Some(json!(vec![Value::Null; level as usize])));
        assert!(!initialize_friend_assist_slots(&mut state, package).unwrap());
        let mut rejected = vec![Value::Null; level as usize];
        rejected.push(existing.clone());
        assert!(set_assist_char_list(&mut state, package, &rejected).is_err());
        assert_eq!(state.get(PATH), Some(json!(vec![Value::Null; level as usize])));
        if level > 0 {
            state.set_value(PATH, json!([existing])).unwrap();
            assert_eq!(initialize_friend_assist_slots(&mut state, package).unwrap(), level > 1);
            assert_eq!(state.get(PATH).unwrap()[0], existing);
        }
        set_assist_char_list(&mut state, package, &[]).unwrap();
        set_assist_char_list(&mut state, package, &vec![Value::Null; 3]).unwrap();
        assert_eq!(state.get(PATH), Some(json!(vec![Value::Null; level as usize])));
        assert_eq!(state.get(&["social","unrelated"]), Some(json!(17)));
    }
    let mut old = PlayerState::default_minimal();
    old.set_value(&["building","roomSlots","slot"], json!({"roomId":"MEETING","level":1,"state":1,"completeConstructTime":100})).unwrap();
    old.set_value(PATH, json!([])).unwrap();
    assert!(crate::construction::complete_upgrade_room_targeted(&mut old, package, "slot", 1, 99).unwrap().completed.is_empty());
    assert!(!initialize_friend_assist_slots(&mut old, package).unwrap());
    old.take_delta_json();
    assert_eq!(crate::construction::complete_upgrade_room_targeted(&mut old, package, "slot", 1, 100).unwrap().completed.len(), 1);
    assert!(initialize_friend_assist_slots(&mut old, package).unwrap());
    assert_eq!(old.get(PATH), Some(json!([null])));
    let delta: Value = serde_json::from_str(&old.take_delta_json().unwrap()).unwrap();
    assert_eq!(delta["playerDataDelta"]["modified"]["social"]["assistCharList"], json!([null]));
    assert_eq!(delta["playerDataDelta"]["modified"]["building"]["roomSlots"]["slot"]["state"], 2);
    let mut old = PlayerState::from_parts(old.snapshot_partitions(true)).unwrap();
    assert_eq!(old.get(PATH), Some(json!([null])));
    old.set_value(PATH, json!([null,null,existing])).unwrap();
    assert!(!initialize_friend_assist_slots(&mut old, package).unwrap());
    set_assist_char_list(&mut old, package, &[]).unwrap();
    assert_eq!(old.get(PATH), Some(json!([null,null,existing])));
    old.take_delta_json();
    let snapshot = old.snapshot_partitions(true);
    assert!(set_assist_char_list(&mut old, None, &[Value::Null, Value::Null, existing.clone()]).is_ok());
    assert!(set_assist_char_list(&mut old, None, &[]).is_err());
    assert!(set_assist_char_list(&mut old, None, &[existing]).is_err());
    assert!(old.take_delta_json().is_none());
    assert_eq!(old.snapshot_partitions(true), snapshot);
    for malformed in [json!({"assistCharList":[false]}), json!({"assistCharList":null})] {
        old.set_value(&["social"], malformed.clone()).unwrap();
        assert!(set_assist_char_list(&mut old, package, &[]).is_err());
        assert_eq!(old.get(&["social"]), Some(malformed));
    }
}
