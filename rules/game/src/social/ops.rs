use std::collections::HashSet;
use crate::social_credit::YESTERDAY_REWARD;
use dtnext_data::record::strings;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{
    assist_rarity_limit, char_row, character_rarity, skill_unlock_requirement, template_unlocked,
    ProfileRow,
};
use dtnext_rules_core::squad::{slot_string, SlotOptions};
use dtnext_state::{MEDAL_BOARD_FIELDS, ObjectRow};

pub use dtnext_rules_core::tables::MEDAL_TABLE;

const ASSIST_LIST: &[&str] = &["social", "assistCharList"];
pub(crate) const MEDAL_BOARD: &[&str] = &["social", "medalBoard"];
pub(crate) const MEDAL_BOARD_LIST: &[&str] = &["social", "medalBoardList"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssistOutcome {
    pub count: usize,
}

pub(crate) struct AssistSlots<'a> {
    package: &'a Package,
    limits: Vec<i64>,
    pub(crate) unlocked: usize,
}

impl<'a> AssistSlots<'a> {
    pub(crate) fn load(state: &mut PlayerState, package: Option<&'a Package>) -> Option<Self> {
        let package = package?;
        let limits = assist_rarity_limit(Some(package));
        if limits.is_empty() {
            return None;
        }
        let unlocked = crate::meeting_board::completed_friend_assist_slots(state).min(limits.len());
        Some(Self { package, limits, unlocked })
    }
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
    let Some(AssistSlots { unlocked: width, .. }) = AssistSlots::load(state, package) else { return Ok(false) };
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
    let Some(AssistSlots { package, limits, unlocked }) = AssistSlots::load(state, package) else {
        if prior.as_deref() == Some(assist_char_list) {
            return Ok(AssistOutcome { count: assist_char_list.iter().filter(|v| !v.is_null()).count() });
        }
        return Err(RuleError::internal("内容包缺少有效的助战栏位限制"));
    };
    if assist_char_list.len() > limits.len() {
        return Err(RuleError::bad_request(format!("助战干员数量超过上限（{}）", limits.len())));
    }
    let mut seen: HashSet<i64> = HashSet::with_capacity(assist_char_list.len());
    for (slot, entry) in assist_char_list.iter().enumerate() {
        // 原生列表按槽位读取；删除助战不能压缩后续槽位、绕过第一槽稀有度限制。
        if entry.is_null() {
            continue;
        }
        RuleError::reject_if(slot >= unlocked, "会客室尚未解锁该助战栏位")?;
        let object = entry.as_object().or_bad_request("助战干员条目必须是对象")?;
        let inst_id = object.field_i64("charInstId").or_bad_request("助战干员缺少 charInstId")?;
        // 先查询职业解锁状态，再借用干员行。错误仍按实例、重复项、职业选项的顺序返回。
        let selection = AssistSelection::read(state, package, object);
        let operator = char_row(state, inst_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知干员实例: {inst_id}")))?;
        let char_id = operator.get_str("charId")
            .ok_or_else(|| RuleError::internal(format!("助战干员实例缺少 charId: {inst_id}")))?;
        if !seen.insert(inst_id) {
            return Err(RuleError::bad_request(format!("助战干员重复: {inst_id}")));
        }
        selection?.validate(package, operator, &char_id)?;
        let limit = limits[slot];
        if limit >= 0 {
            let rarity = package.character(&char_id)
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
    let old = prior.unwrap_or_default();
    if old.iter().skip(unlocked).any(|entry| {
        entry["charInstId"].as_i64().is_some_and(|id| seen.contains(&id))
    }) {
        return Err(RuleError::bad_request("duplicate friend assist selection"));
    }
    // 会客室降级时仅替换已解锁的前缀，保留其余槽位的原选择。
    let mut entries = assist_char_list[..assist_char_list.len().min(unlocked)].to_vec();
    entries.resize(unlocked, Value::Null);
    if !entries.iter().eq(old.iter().take(unlocked)) {
        entries.extend(old.into_iter().skip(unlocked));
        state.set_value(ASSIST_LIST, Value::Array(entries))?;
        crate::mission::progress::on_set_assist_char_list(state, package)?;
    }
    Ok(AssistOutcome { count: seen.len() })
}

struct AssistSelection<'a> {
    base: Option<&'a Map<String, Value>>,
    templates: Option<&'a Map<String, Value>>,
}

impl<'a> AssistSelection<'a> {
    fn read(state: &mut PlayerState, package: &Package, entry: &'a Map<String, Value>) -> RuleResult<Self> {
        let current = slot_string(entry, "currentTmpl")?;
        let templates = match entry.get("tmpl") {
            None | Some(Value::Null) => None,
            Some(Value::Object(templates)) => Some(templates),
            _ => return Err(RuleError::bad_request("助战 tmpl 必须是对象或 null")),
        };
        if let Some(id) = current {
            if !template_unlocked(state, package, id) {
                return Err(RuleError::bad_request(format!("助战职业模板尚未解锁: {id}")));
            }
            if !templates.is_some_and(|templates| templates.contains_key(id)) {
                return Err(RuleError::bad_request("助战缺少当前职业的 tmpl 选项"));
            }
        }
        // 指定职业时只校验请求中的模板。未指定时另按基础职业校验顶层选项。
        Ok(Self { base: current.is_none().then_some(entry), templates })
    }

    fn validate(self, package: &Package, operator: ObjectRow<'_>, char_id: &str) -> RuleResult {
        if let Some(templates) = self.templates {
            let allowed = package.patch_info(char_id)
                .and_then(|record| record.list("TmplIds"));
            for (id, options) in templates {
                if !strings(allowed).any(|candidate| candidate == id) {
                    return Err(RuleError::bad_request(format!("助战职业模板不属于干员: {id}")));
                }
                let options = options.as_object().or_bad_request("助战职业选项必须是对象")?;
                let profile = ProfileRow::template(operator, id)
                    .ok_or_else(|| RuleError::bad_request(format!("未拥有助战职业模板: {id}")))?;
                validate_assist_options(package, operator, profile, SlotOptions::parse(options)?)?;
            }
        }
        if let Some(options) = self.base {
            let profile = ProfileRow::for_selection(operator, char_id).or_internal("助战干员基础职业缺失")?;
            validate_assist_options(package, operator, profile, SlotOptions::parse(options)?)?;
        }
        Ok(())
    }
}

fn validate_assist_options(
    package: &Package,
    operator: ObjectRow<'_>,
    profile: ProfileRow<'_>,
    options: SlotOptions,
) -> RuleResult {
    let char_id = profile.base_id.as_ref();
    let template = profile.id();
    let skill_index = options.skill_index();
    RuleError::reject_if(skill_index < -1, "助战技能下标无效")?;
    if skill_index >= 0 {
        let skills = profile.skills();
        let skill = skills.as_ref().and_then(|skills| skills.get(skill_index as usize));
        RuleError::reject_if(!skill.is_some_and(dtnext_rules_core::character::skill_unlocked), "助战技能不存在或尚未解锁")?;
        let definition = if template == char_id {
            package.character(char_id)
        } else {
            package.character_patch(template)
        };
        let skill_definition = definition
            .and_then(|definition| definition.list("Skills"))
            .and_then(|skills| skills.table(skill_index as usize))
            .or_bad_request("助战技能不在干员内容定义中")?;
        let required = skill_unlock_requirement(&skill_definition)
            .or_internal("助战技能缺少解锁条件")?;
        let current = (
            operator.get_i64("evolvePhase").unwrap_or(0),
            operator.get_i64("level").unwrap_or(1),
        );
        RuleError::reject_if(current < required, "助战技能尚未满足解锁条件")?;
    }
    if let Some(equip_id) = options.current_equip.as_deref() {
        let (info, _) = dtnext_rules_core::equipment::lookup(package, equip_id)
            .or_bad_request("助战模组不存在")?;
        RuleError::reject_if(info.char_id != char_id || info.template_id != template, "助战模组不属于所选干员职业")?;
        let selectable = profile.data.member("equip").and_then(|equips| equips.get_value(equip_id))
            .as_ref().is_some_and(dtnext_rules_core::equipment::selectable);
        RuleError::reject_if(!selectable || operator.get_i64_or_zero("evolvePhase") < info.show_phase,
            "助战模组未拥有、未解锁或尚不可用")?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MedalOutcome {
    pub medal_ids: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum MedalBoard<'a> {
    Empty,
    Custom(&'a str),
    Template(&'a str),
}

impl<'a> MedalBoard<'a> {
    fn parse(kind: &str, custom: Option<&'a str>, template: Option<&'a str>) -> Option<Self> {
        match kind {
            "EMPTY" => Some(Self::Empty),
            "CUSTOM" => custom.map(Self::Custom),
            "TEMPLATE" => template.map(Self::Template),
            _ => None,
        }
    }

    fn saved_type(row: &Value) -> &str {
        match row["type"].as_i64() {
            Some(0) => "EMPTY",
            Some(1) => "CUSTOM",
            Some(2) => "TEMPLATE",
            _ => row["type"].str_or_empty(),
        }
    }

    pub(crate) fn legacy(row: &'a Value) -> Self {
        let [custom, group] = MEDAL_BOARD_FIELDS.map(|(stored, wire)| {
            row.get(stored).or_else(|| row.get(wire)).and_then(Value::as_str)
        });
        Self::parse(Self::saved_type(row), custom, Some(group.unwrap_or_default())).unwrap_or(Self::Empty)
    }

    pub(crate) fn listed(row: &'a Value) -> Option<Self> {
        let [custom, group] = MEDAL_BOARD_FIELDS.map(|(stored, wire)| {
            [wire, stored].into_iter().find_map(|key| row[key].as_str().filter(|id| !id.is_empty()))
        });
        Self::parse(Self::saved_type(row), custom, group)
    }

    // 显式空板在列表中占位，旧存档的单个空板则表示没有选择。
    pub(crate) fn legacy_selection(self) -> Option<Self> {
        match self {
            Self::Empty | Self::Custom("") | Self::Template("") => None,
            _ => Some(self),
        }
    }

    fn fields(self) -> (&'static str, Option<&'a str>, &'a str) {
        match self {
            Self::Empty => ("EMPTY", None, ""),
            Self::Custom(index) => ("CUSTOM", Some(index), ""),
            Self::Template(group) => ("TEMPLATE", None, group),
        }
    }

    fn entry(self) -> Value {
        let (kind, index, group) = self.fields();
        json!({"type":kind, "customIndex":index.unwrap_or_default(), "templateGroupId":group})
    }

    fn snapshot(self, medal_ids: &[String]) -> Value {
        let (kind, index, group) = self.fields();
        json!({"type":kind, "custom":index, "template":group, "templateMedalList":medal_ids})
    }

    fn resolve(
        state: &mut PlayerState,
        package: Option<&Package>,
        kind: &str,
        custom: &'a str,
        template: &'a str,
    ) -> RuleResult<(Self, Vec<String>)> {
        let board = Self::parse(kind, Some(custom), Some(template))
            .ok_or_else(|| RuleError::bad_request(format!("未知名片勋章板类型: {kind}")))?;
        let ids = match board {
            Self::Empty => Vec::new(),
            Self::Custom(index) => {
                validate_custom_medals(state, index)?;
                Vec::new()
            }
            Self::Template(group) => {
                let package = package.or_internal("内容包未加载，无法校验勋章模板")?;
                owned_template_medals(state, package, group).ok_or_else(|| {
                    RuleError::bad_request(format!("未知名片勋章模板组: {group}"))
                })?
            }
        };
        Ok((board, ids))
    }
}

pub fn set_card_show_medal(
    state: &mut PlayerState,
    package: Option<&Package>,
    board_type: &str,
    custom_index: &str,
    template_group: &str,
) -> RuleResult<MedalOutcome> {
    let (board, medal_ids) = MedalBoard::resolve(state, package, board_type, custom_index, template_group)?;
    state.set_value(MEDAL_BOARD, board.snapshot(&medal_ids))?;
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
    let mut first = None;
    for choice in choices {
        let (board, ids) = MedalBoard::resolve(
            state, package, &choice.board_type, &choice.custom_index, &choice.template_group,
        )?;
        first.get_or_insert_with(|| board.snapshot(&ids));
        list.push(board.entry());
    }
    state.set_value(MEDAL_BOARD_LIST, Value::Array(list))?;
    state.set_value(MEDAL_BOARD, first.unwrap_or_else(|| MedalBoard::Empty.snapshot(&[])))?;
    Ok(())
}

pub(crate) fn legacy_medal_board_list(social: &Map<String, Value>) -> Vec<Value> {
    social.get("medalBoard").map(MedalBoard::legacy).and_then(MedalBoard::legacy_selection)
        .into_iter().map(MedalBoard::entry).collect()
}

pub(crate) fn owned_template_medals(
    state: &mut PlayerState,
    package: &Package,
    template_group: &str,
) -> Option<Vec<String>> {
    let base = medal_group_medals(package, template_group)?;
    let mut ids = Vec::with_capacity(base.len());
    for medal_id in base {
        let advanced = package.medal(&medal_id)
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

pub(crate) fn custom_medal_layout(state: &mut PlayerState, index: &str) -> Option<Value> {
    state.get(&["medal", "custom", "customs", index])
}

fn validate_custom_medals(state: &mut PlayerState, custom_index: &str) -> RuleResult {
    let layout = custom_medal_layout(state, custom_index).or_bad_request("名片自定义勋章布局不存在")?;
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
    let root = package.root(MEDAL_TABLE)?;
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
    let Some(Value::Object(mut reward)) = state.get(YESTERDAY_REWARD) else {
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
    state.set_value(YESTERDAY_REWARD, Value::Object(reward))?;
    if point > 0 {
        dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, point)?;
        // ReceiveSocialPoint 只统计领取昨日信用，不统计其他信用来源。
        if let Some(package) = package {
            dtnext_rules_core::mission::on_receive_social_point(state, package, point)?;
        }
    }
    Ok(SocialPointOutcome { point })
}
