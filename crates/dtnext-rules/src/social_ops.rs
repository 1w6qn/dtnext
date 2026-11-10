//! 社交管理的存档侧操作（助战干员 / 名片勋章板 / 领取社交点）。
//!
//! 语义对齐参考实现（D:/develop/DoctorateTs/app/game/modules/social/social-manager.ts）：
//! - setAssistCharList：干员实例必须真实存在（troop.chars 的键），通过后整段覆盖 social.assistCharList；
//! - setCardShowMedal：type 必须 属于 EMPTY/CUSTOM/TEMPLATE；TEMPLATE 按 medal_table 的模板组展开，
//!   并追加进阶勋章，最后只保留玩家已获得的勋章（medal.medals 的键）；
//! - receiveSocialPoint：领取 social.yesterdayReward 的助战 + 宿舍信用，清零后计入 status.socialPoint。
//!
//! 本模块只做规则与状态写入，不碰网络/时间；响应增量由分片层编码。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

/// 名片勋章板模板表与根类（medal_table 顶层是 MedalData：MedalList + MedalTypeData）。
pub const MEDAL_TABLE: &str = "medal_table";
pub const MEDAL_ROOT_CLASS: &str = "clz_Torappu_MedalData";

/// 名片勋章板允许的类型（客户端 NameCardMedalType）。
const MEDAL_BOARD_TYPES: [&str; 3] = ["EMPTY", "CUSTOM", "TEMPLATE"];

/// setAssistCharList 的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssistOutcome {
    /// 写入的助战条目数。
    pub count: usize,
}

/// 助战槽位/稀有度上限的兜底值（内容包 gamedata_const.FriendAssistRarityLimit 实测 [4,-1,-1]：
/// 槽 0 最多 TIER_5，槽 1/2 不限；槽位数 = 列表长度 = 3）。
const DEFAULT_ASSIST_RARITY_LIMIT: [i64; 3] = [4, -1, -1];

/// 助战干员列表：校验槽位数/重复/稀有度后整段覆盖。
///
/// 槽位数与每槽稀有度上限来自 gamedata_const.FriendAssistRarityLimit（2.7.71 实测 [4,-1,-1]）：
/// 槽 0 最多 TIER_5（Rarity=4），槽 1/2 不限；槽位数 = 列表长度 = 3。客户端
/// FriendAssistState.OverrideCharSelect 也按槽下标读该数组并本地拦截超稀有度。
/// 客户端字段（skillIndex/currentEquip/currentTmpl 等）原样透传；只校验被读取的 charInstId。
pub fn set_assist_char_list(
    state: &mut PlayerState,
    package: Option<&Package>,
    assist_char_list: &[Value],
) -> Result<AssistOutcome, RuleError> {
    let rarity_limit = assist_rarity_limit(package);
    tracing::debug!("assist rarity limit from gamedata_const: {:?}", rarity_limit);
    if assist_char_list.len() > rarity_limit.len() {
        return Err(RuleError::bad_request(format!(
            "助战干员数量超过上限（{}）",
            rarity_limit.len()
        )));
    }
    let mut seen: HashSet<i64> = HashSet::with_capacity(assist_char_list.len());
    for (slot, entry) in assist_char_list.iter().enumerate() {
        let Some(object) = entry.as_object() else {
            return Err(RuleError::bad_request("助战干员条目必须是对象"));
        };
        let Some(inst_id) = object.get("charInstId").and_then(Value::as_i64) else {
            return Err(RuleError::bad_request("助战干员缺少 charInstId"));
        };
        let key = inst_id.to_string();
        let Some(char_id) = state
            .get(&["troop", "chars", key.as_str()])
            .and_then(|char| char.get("charId").and_then(Value::as_str).map(str::to_string))
        else {
            return Err(RuleError::bad_request(format!(
                "未知干员实例: {inst_id}"
            )));
        };
        if !seen.insert(inst_id) {
            return Err(RuleError::bad_request(format!(
                "助战干员重复: {inst_id}"
            )));
        }
        let limit = rarity_limit[slot];
        if limit >= 0 {
            if let Some(package) = package {
                let rarity = char_rarity_index(package, &char_id);
                if rarity > limit {
                    return Err(RuleError::bad_request(format!(
                        "助战位 {} 的干员稀有度超过上限",
                        slot + 1
                    )));
                }
            }
        }
    }
    state.set_value(
        &["social", "assistCharList"],
        Value::Array(assist_char_list.to_vec()),
    )?;
    // 任务事件：设置助战干员列表（SetAssistCharList），每次成功提交计 1。
    if let Some(package) = package {
        crate::mission::on_set_assist_char_list(state, package)?;
    }
    Ok(AssistOutcome {
        count: assist_char_list.len(),
    })
}

/// 每槽稀有度上限（读 gamedata_const.FriendAssistRarityLimit；缺包/缺字段回退实测值）。
fn assist_rarity_limit(package: Option<&Package>) -> Vec<i64> {
    let parsed = package
        .and_then(|package| package.root_record("gamedata_const", "clz_Torappu_GameDataConsts"))
        .and_then(|root| root.list("FriendAssistRarityLimit"))
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.i64(index))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if parsed.is_empty() {
        DEFAULT_ASSIST_RARITY_LIMIT.to_vec()
    } else {
        parsed
    }
}

/// 干员稀有度索引（character_table.Rarity 枚举：TIER_1 = 0 … TIER_6 = 5）。
fn char_rarity_index(package: &Package, char_id: &str) -> i64 {
    package
        .record("character_table", "Characters", char_id)
        .and_then(|record| record.i64("Rarity"))
        .unwrap_or(0)
}

/// setCardShowMedal 的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MedalOutcome {
    /// 写入后的模板勋章列表（EMPTY/CUSTOM 为空）。
    pub medal_ids: Vec<String>,
}

/// 设置名片展示勋章板。
///
/// type = TEMPLATE 时按 medal_table 的模板组展开并追加进阶勋章；未知类型/模板组 → 400。
pub fn set_card_show_medal(
    state: &mut PlayerState,
    package: Option<&Package>,
    board_type: &str,
    custom_index: &str,
    template_group: &str,
) -> Result<MedalOutcome, RuleError> {
    if !MEDAL_BOARD_TYPES.contains(&board_type) {
        return Err(RuleError::bad_request(format!(
            "未知名片勋章板类型: {board_type}"
        )));
    }
    let mut medal_ids = Vec::new();
    if board_type == "TEMPLATE" {
        let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验勋章模板"))?;
        let base = medal_group_medals(package, template_group).ok_or_else(|| {
            RuleError::bad_request(format!("未知名片勋章模板组: {template_group}"))
        })?;
        medal_ids = expand_advanced_medals(package, &base);
        let owned: HashSet<String> = state
            .object_keys(&["medal", "medals"])
            .unwrap_or_default()
            .into_iter()
            .collect();
        medal_ids.retain(|medal_id| owned.contains(medal_id));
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
    state.set_value(&["social", "medalBoard"], board)?;
    Ok(MedalOutcome { medal_ids })
}

/// 按模板组取初始勋章 id 列表：模板组名含 Activity/Rogue 决定分组表，其余走空分组（与参考实现一致）。
fn medal_group_medals(package: &Package, template_group: &str) -> Option<Vec<String>> {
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
        if entry.str("Key") != Some(group_id) {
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

/// receiveSocialPoint 的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SocialPointOutcome {
    /// 本次实际入账的信用点数（0 = 无可领）。
    pub point: i64,
}

/// 领取昨日社交信用：canReceive 时把助战 + 宿舍额清零并累加到 status.socialPoint。
///
/// 两次读取之间不清零其它字段；重复请求第二次因 canReceive=0 返回 0。
pub fn receive_social_point(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<SocialPointOutcome, RuleError> {
    let mut reward = match state.get(&["social", "yesterdayReward"]) {
        Some(Value::Object(object)) => Value::Object(object),
        _ => return Ok(SocialPointOutcome::default()),
    };
    let can_receive = reward
        .get("canReceive")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if can_receive == 0 {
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
        object.insert("canReceive".to_string(), json!(0));
    }
    state.set_value(&["social", "yesterdayReward"], reward)?;
    if point > 0 {
        let current = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
        state.set_i64(
            &["status", "socialPoint"],
            current.saturating_add(point),
        )?;
        // 任务事件：领取社交点（ReceiveSocialPoint）。
        if let Some(package) = package {
            crate::mission::on_receive_social_point(state, package, point)?;
        }
    }
    Ok(SocialPointOutcome { point })
}
