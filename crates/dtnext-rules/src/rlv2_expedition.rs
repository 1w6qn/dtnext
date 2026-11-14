//! /rlv2/expeditionChoice 与 /rlv2/game/confirmExpeditonReturn（切片 194）。
//!
//! 证据（A 级抓包 2+2 组，见 docs/research/rlv2-node-events.md §expedition）：
//! - expeditionChoice 请求 {choice:<干员 instId>, leave:0}：消费 EXPEDITION pending，把
//!   原 SCENE（复用其 index）内容换成结果场景 {id:<Choice.NextSceneId>, choices:{choice_leave:1},
//!   choiceAdditional:{choice_leave:{rewards:[]}}}，troop.expedition 去重追加干员；响应顶层 result=1
//!  （res_1801/1802、res_2361/2362）。
//! - confirmExpeditonReturn 空体（res_1813/2390）：按 troop.expeditionReturn 结算——rewards 逐件
//!   发道具（rogue_3_gold→property.gold、rogue_3_vision→module.vision），char[].isUpgrade=true 的
//!   干员按 CharUpgradeTable 进阶（evolvePhase/skills/unlock/upgradePhase/upgradeLimited），清
//!   troop.expedition/expeditionReturn/hasExpeditionReturn，按新 vision 重新揭示当前层；响应带
//!   pushMessage rlv2LoseCharBuff（charList 为空）。
//! - 官方 confirm 前会先调 /rlv2/confirmPredict 把 state 置 WAIT_MOVE、清 pending（res_1811），
//!   所以本端点不动 state/pending（抓包前态即 WAIT_MOVE）。
//!
//! WEAK（本切片未覆盖，后续切片接入）：
//! - expeditionReturn 的**产生**点在层推进（event.ts checkZoneEnd 之后 applyExpeditionReturn），
//!   本切片只消费已有的 expeditionReturn（写作用域不含 rlv2.rs 的层推进分支）；
//! - leave=true 无抓包样本，按参考实现口径实现：移除 EXPEDITION 与原 SCENE、回 WAIT_MOVE；
//! - isCure=true 的排异解除 buff、_population 希望结算等参考实现额外效果，抓包里 charList 为空，未实现；
//! - reward 的 instId 字段（归属干员）对 GOLD/VISION 无意义，其他类型按通用发奖处理。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{rlv2, RuleError};

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";

/// 内容包 Choices.Type：派遣类选项（与 rlv2.rs 的 CHOICE_EXPEDITION* 同值）。
const CHOICE_EXPEDITION: i64 = 8;
const CHOICE_EXPEDITION_ALL: i64 = 15;
const CHOICE_EXPEDITION_RETURN_ALL: i64 = 16;

const EV_EXPEDITION: &str = "EXPEDITION";

/// confirmExpeditonReturn 的结算结果：是否改档 + pushMessage charList。
#[derive(Debug, Clone, Default)]
pub struct ConfirmExpeditionOutcome {
    pub changed: bool,
    pub char_list: Vec<String>,
}

/// 派遣选项（/rlv2/expeditionChoice）。
///
/// 先完整校验（EXPEDITION 事件、choice 对应内容包选项、干员都在队伍里），全部通过后才改档，
/// 400 时零变更。返回 true 表示确实改了档，shard 只在 true 时写 WAL。
///
/// 幂等：重复提交同一 choice 时干员不重复入列；但 EXPEDITION 已被消费，第二次返回 400（与
/// 官方一次性事件语义一致，客户端不会重放成功的命令）。
pub fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    choice: &str,
    leave: bool,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if current.get("player").is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    if is_idle(&current) {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut player = current.get("player").cloned().unwrap_or(Value::Null);
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // EXPEDITION 事件携带 `_originEventIndex`（被消费的 SCENE index）与 `_choiceId`（派遣选项 id）。
    let Some(expedition_event) = pending
        .iter()
        .find(|event| event.get("type").and_then(Value::as_str) == Some(EV_EXPEDITION))
    else {
        return Err(RuleError::bad_request("当前没有待处理的派遣事件"));
    };
    let expedition = expedition_event
        .get("content")
        .and_then(|content| content.get("expedition"));
    let origin_index = expedition
        .and_then(|expedition| expedition.get("_originEventIndex"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let choice_id = expedition
        .and_then(|expedition| expedition.get("_choiceId"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if origin_index.is_empty() || choice_id.is_empty() {
        return Err(RuleError::bad_request("派遣事件内容缺失"));
    }
    let Some((choice_type, next_scene)) = find_choice(&detail, &choice_id) else {
        return Err(RuleError::bad_request(format!("未知的场景选项：{choice_id}")));
    };
    if !matches!(
        choice_type,
        CHOICE_EXPEDITION | CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL
    ) {
        return Err(RuleError::bad_request("该选项不是派遣选项"));
    }
    if leave {
        // 无抓包样本（WEAK）：取消派遣 = 移除 EXPEDITION 与原 SCENE，回 WAIT_MOVE。
        let mut pending: Vec<Value> = pending;
        let before = pending.len();
        pending.retain(|event| {
            let ty = event.get("type").and_then(Value::as_str);
            let index = event.get("index").and_then(Value::as_str);
            ty != Some(EV_EXPEDITION) && index != Some(origin_index.as_str())
        });
        if pending.len() == before {
            return Ok(false);
        }
        player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
        player["pending"] = Value::Array(pending);
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(true);
    }
    if next_scene.is_empty() {
        return Err(RuleError::bad_request("派遣选项缺少结果场景"));
    }
    // 请求 choice 可能是逗号分隔的多个 instId；逐个校验存在性后再改档。
    let ids: Vec<String> = choice
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(RuleError::bad_request("未选择派遣干员"));
    }
    // troop 是 current 的兄弟节（不是 player 的子节，官方存档/抓包结构）。
    let troop = current.get("troop").cloned().unwrap_or(Value::Null);
    let Some(chars) = troop.get("chars").and_then(Value::as_object) else {
        return Err(RuleError::bad_request("队伍数据缺失"));
    };
    for id in &ids {
        if !chars.contains_key(id) {
            return Err(RuleError::bad_request(format!("干员不在队伍中：{id}")));
        }
    }
    // 结果场景只保留终结选项 choice_leave（抓包 res_1801 形状，无 independent 字段）。
    let scene = json!({
        "id": next_scene,
        "choices": { "choice_leave": 1 },
        "choiceAdditional": { "choice_leave": { "rewards": [] } },
    });
    let mut pending: Vec<Value> = pending
        .into_iter()
        .filter(|event| event.get("type").and_then(Value::as_str) != Some(EV_EXPEDITION))
        .collect();
    let mut replaced = false;
    for event in pending.iter_mut() {
        if event.get("index").and_then(Value::as_str) == Some(origin_index.as_str())
            && event.get("type").and_then(Value::as_str) == Some("SCENE")
        {
            event["content"] = json!({ "scene": scene.clone() });
            replaced = true;
            break;
        }
    }
    if !replaced {
        pending.push(json!({
            "index": origin_index,
            "type": "SCENE",
            "content": { "scene": scene },
        }));
    }
    let mut troop = troop;
    let mut expedition_list = troop
        .get("expedition")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for id in &ids {
        if !expedition_list
            .iter()
            .any(|value| value.as_str() == Some(id.as_str()))
        {
            expedition_list.push(json!(id));
        }
    }
    troop["expedition"] = Value::Array(expedition_list);
    // 抓包：state 保持 PENDING（结果场景仍待客户端处理）。
    player["state"] = json!("PENDING");
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "troop"], troop)?;
    Ok(true)
}

/// 派遣归来结算（/rlv2/game/confirmExpeditonReturn，空体）。
///
/// 幂等：已无归来数据时返回 changed=false（重复提交 200 空 delta，不报错）。
pub fn confirm_expedition_return(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<ConfirmExpeditionOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if is_idle(&current) {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let troop = current.get("troop").cloned().unwrap_or(Value::Null);
    let has_return = troop
        .get("hasExpeditionReturn")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let expedition_return = troop
        .get("expeditionReturn")
        .cloned()
        .unwrap_or(Value::Null);
    if !has_return || expedition_return.is_null() {
        return Ok(ConfirmExpeditionOutcome::default());
    }
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();
    let buff_before = current.get("buff").cloned();
    let map_before = current.get("map").cloned();
    // 1) 发奖：rogue_3_gold→property.gold、rogue_3_vision→module.vision（抓包 res_1813）。
    if let Some(rewards) = expedition_return.get("rewards").and_then(Value::as_array) {
        for reward in rewards {
            let id = reward.get("id").and_then(Value::as_str).unwrap_or("");
            if id.is_empty() {
                continue;
            }
            let count = reward.get("count").and_then(Value::as_i64).unwrap_or(1);
            let item = json!({ "id": id, "count": count });
            rlv2::grant_reward_item(
                state,
                pkg,
                &theme,
                &detail,
                &mut player,
                &mut current,
                &item,
                now,
            )?;
        }
    }
    // 2) 干员进阶：isUpgrade=true 的按 CharUpgradeTable 当前阶→目标阶应用（isCure 未实现）。
    let returns = expedition_return
        .get("char")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let upgrade_rows = char_upgrade_rows(&detail);
    let mut troop = troop;
    if let Some(chars) = troop.get_mut("chars").and_then(Value::as_object_mut) {
        for entry in &returns {
            let inst_id = entry.get("instId").and_then(Value::as_str).unwrap_or("");
            if inst_id.is_empty() {
                continue;
            }
            let is_upgrade = entry
                .get("isUpgrade")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let Some(character) = chars.get_mut(inst_id) else {
                continue;
            };
            if is_upgrade && apply_char_upgrade(character, &upgrade_rows) {
                // 抓包 pushMessage.rlv2LoseCharBuff.charList 为空（无排异解除），这里只记录进阶干员，
                // 不放进 charList。
            }
        }
    }
    // 3) 清空派遣状态（抓包 troop.expedition [] / expeditionReturn null / hasExpeditionReturn false）。
    troop["expedition"] = json!([]);
    troop["expeditionReturn"] = Value::Null;
    troop["hasExpeditionReturn"] = json!(false);
    // 4) 按新 vision 重新揭示当前层（抓包 zone3 x=1 列由 UNKNOWN 变真实节点）。
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let vision = current
        .get("module")
        .and_then(|module| module.get("vision"))
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if zone > 0 {
        if let Some(mut map) = current.get("map").cloned() {
            let zone_key = zone.to_string();
            if rlv2::reveal_entry_layer(state, &zone_key, &mut map, vision)? {
                current["map"] = map;
            }
        }
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "troop"], troop)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    if current.get("buff") != buff_before.as_ref() {
        if let Some(buff) = current.get("buff").cloned() {
            state.set_value(&["rlv2", "current", "buff"], buff)?;
        }
    }
    if current.get("map") != map_before.as_ref() {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    Ok(ConfirmExpeditionOutcome {
        changed: true,
        char_list: Vec::new(),
    })
}

/// 当前对局主题（NONE/空态返回 None，与 rlv2.rs 同口径）。
fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get(&["rlv2", "current", "game", "theme"])
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|theme| !theme.is_empty())
}

/// 无对局空态（state 为 NONE/空）。
fn is_idle(current: &Value) -> bool {
    let state = current
        .get("player")
        .and_then(|player| player.get("state"))
        .and_then(Value::as_str);
    matches!(state, None | Some("") | Some("NONE"))
}

/// 从内容包 Choices 读 (Type, NextSceneId)。
fn find_choice(detail: &Record<'_>, id: &str) -> Option<(i64, String)> {
    let list = detail.list("Choices")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        if entry.str("Key") != Some(id) {
            continue;
        }
        let Some(value) = entry.table("Value") else {
            continue;
        };
        return Some((
            value.i64("Type").unwrap_or(0),
            value.str("NextSceneId").unwrap_or_default().to_string(),
        ));
    }
    None
}

/// 内容包 CharUpgradeTable：(当前 evolvePhase, 目标 evolvePhase, 目标 skillSpecializeLevel)。
///
/// 表键是当前进阶阶段（row0 的 enum Key=0 在 flatbuffers 里省略，读到 None 按 0 处理）；
/// Value 字段 PascalCase（clz_Torappu_RoguelikeTopicDetailConst_CharUpgradeData）。
fn char_upgrade_rows(detail: &Record<'_>) -> Vec<(i64, i64, i64)> {
    let mut out = Vec::new();
    // CharUpgradeTable 在 DetailConst 下（不是 detail 顶层）。
    let Some(consts) = detail.table("DetailConst") else {
        return out;
    };
    let Some(list) = consts.list("CharUpgradeTable") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let current = entry.i64("Key").unwrap_or(0);
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(target) = value.i64("EvolvePhase") else {
            continue;
        };
        let specialize = value.i64("SkillSpecializeLevel").unwrap_or(0);
        out.push((current, target, specialize));
    }
    out
}

/// 应用一次干员进阶（抓包 char_4116_blkkgt：E1→E2，skills[2] 解锁并 specialization=3）。
///
/// 官方进阶不改 level/exp/mainSkillLvl；upgradeLimited 置 false、upgradePhase +1。
/// 返回是否真的进阶（找不到当前阶对应行时 no-op）。
fn apply_char_upgrade(character: &mut Value, rows: &[(i64, i64, i64)]) -> bool {
    let current = character
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let Some((_, target, specialize)) = rows.iter().find(|(key, _, _)| *key == current) else {
        return false;
    };
    let target = *target;
    character["evolvePhase"] = json!(target);
    let upgrade_phase = character
        .get("upgradePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    character["upgradePhase"] = json!(upgrade_phase + 1);
    character["upgradeLimited"] = json!(false);
    if let Some(skills) = character.get_mut("skills").and_then(Value::as_array_mut) {
        if !skills.is_empty() {
            let raw = usize::try_from(target).unwrap_or(usize::MAX);
            let index = raw.min(skills.len() - 1);
            if let Some(skill) = skills.get_mut(index) {
                skill["unlock"] = json!(1);
                skill["specializeLevel"] = json!(*specialize);
            }
        }
    }
    true
}
