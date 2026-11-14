//! /rlv2/readEndingChange、/rlv2/nodeMission/{closeTip,confirm}、/rlv2/getTicketAssistList
//! 与 /rlv2/recruitAssistChar（切片 193）。
//!
//! 证据（docs/research/rlv2-node-events.md；抓包 D:/develop/DoctorateTs/reference/tmp）：
//! - readEndingChange（4/4 样本，请求体 {}）：响应只把 player.chgEnding true→false，
//!   toEnding / state / pending 均不变，无 pending 消费；语义 = 确认已读结局变更提示。
//! - nodeMission/closeTip（1 样本）：只把 player.nodeMission.tip 置 true，state 仍 1。
//! - nodeMission/confirm（1 样本）：nodeMission.state 1→2，pending 前插一条 SCENE
//!   （scene = 内容包 taskData[missionId].rewardSceneId，抓包 scene_ro2_taskreward3_enter；
//!   choices 为家族 TRADE 选项的 3 个子集，choiceAdditional 每键 {"rewards":[]}，
//!   independent=true），player.state=PENDING。
//! - getTicketAssistList：只给指定招募券追加 assistList（官方按 profession 填好友助战），
//!   ticket 的 state/list/needAssist 不变；本仓社交数据未接入 → 按职业返回空数组。
//! - recruitAssistChar：成功路径需要好友助战的完整干员快照（社交数据），本仓未接入 →
//!   400 fail-closed，不写档（与 Lead 口径一致）。
//!
//! WEAK：
//! - nodeMission/confirm 的 3 个候选是抓包 5 选 3 的子集；子集规则（过滤条件/权重）
//!   未知，本实现按 Key 排序后用确定性 seed 取 3（WAL 重放同 now 同结果）。
//! - nodeMission/giveUp 无样本、不在本切片（未实现）；closeTip 在无 nodeMission 时静默 no-op。
//! - getTicketAssistList 不校验 ticket 状态（官方样本只在 state=1 时调用）。
//! - recruitAssistChar 的 400 是临时口径，社交数据接入后需补成功路径。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::workshop_synth::{SeededRng, WorkshopRng};
use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
/// 内容包 Choices[].type：TRADE（固定奖励选项，抓包任务奖励场景全是 TRADE）。
const CHOICE_TYPE_TRADE: i64 = 4;
/// 任务奖励场景一次展示的选项数（抓包 scene_ro2_taskreward3_enter 为 5 选 3）。
const TASK_REWARD_CHOICES: usize = 3;

fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

/// 确认已读结局变更（/rlv2/readEndingChange）。
///
/// 官方 4/4 抓包：上一个响应把 player.toEnding 换成新结局并置 chgEnding=true 后，
/// 客户端弹提示、用户确认，本端点只清 chgEnding，不改 toEnding/state/pending。
/// 已清过（chgEnding=false）时为幂等 no-op，返回 false（shard 不写 WAL）。
pub fn read_ending_change(state: &mut PlayerState) -> Result<bool, RuleError> {
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(no_run());
    };
    if player.get("chgEnding").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    player["chgEnding"] = json!(false);
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(true)
}

/// 关闭节点任务提示（/rlv2/nodeMission/closeTip）。
///
/// 官方样本：只把 player.nodeMission.tip 由 false 置 true，nodeMission.state 保持 1，
/// pending/state 不变。无 nodeMission 或已 true 时幂等 no-op。
pub fn close_node_mission_tip(state: &mut PlayerState) -> Result<bool, RuleError> {
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(no_run());
    };
    let Some(mission) = player.get("nodeMission") else {
        return Ok(false);
    };
    if !mission.is_object() {
        return Ok(false);
    }
    if mission.get("tip").and_then(Value::as_bool) == Some(true) {
        return Ok(false);
    }
    if let Some(obj) = player.get_mut("nodeMission").and_then(Value::as_object_mut) {
        obj.insert("tip".into(), json!(true));
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(true)
}

/// 确认完成节点任务（/rlv2/nodeMission/confirm）。
///
/// 官方样本：nodeMission.state 1→2，pending 前插任务奖励 SCENE
/// （taskData[missionId].RewardSceneId），player.state=PENDING。
/// 非 state=1（已确认/无任务）时幂等 no-op；未知任务 id 按坏请求拒绝（零变更）。
pub fn confirm_node_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(no_run());
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(no_run());
    };
    let Some(mission) = player.get("nodeMission").and_then(Value::as_object) else {
        return Ok(false);
    };
    if mission.get("state").and_then(Value::as_i64).unwrap_or(0) != 1 {
        return Ok(false);
    }
    let mission_id = mission
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if mission_id.is_empty() {
        return Ok(false);
    }
    let Some(scene_id) = task_reward_scene(&detail, &mission_id) else {
        return Err(RuleError::bad_request(format!("未知节点任务：{mission_id}")));
    };
    let rng_seed = seed(now, &theme, &format!("node-mission|{mission_id}"));
    let scene = task_reward_scene_content(&detail, &scene_id, rng_seed);
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let seq = next_event_index(state)?;
    pending.insert(
        0,
        json!({
            "index": format!("e_{seq}"),
            "type": "SCENE",
            "content": { "scene": scene },
        }),
    );
    set_event_seq(state, seq + 1)?;
    player["state"] = json!("PENDING");
    player["pending"] = Value::Array(pending);
    if let Some(obj) = player.get_mut("nodeMission").and_then(Value::as_object_mut) {
        obj.insert("state".into(), json!(2));
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(true)
}

/// 读取招募券助战列表（/rlv2/getTicketAssistList）。
///
/// 官方样本：只给 ticket 追加 assistList（好友助战快照），ticket 的 state/list/needAssist
/// 保持不变。本仓社交数据未接入：按请求 profession 返回该职业的空数组（Lead 批准口径）。
/// 招募券不存在按坏请求拒绝（400，零变更）。
pub fn get_ticket_assist_list(
    state: &mut PlayerState,
    ticket_index: &str,
    profession: &str,
) -> Result<bool, RuleError> {
    if current_theme(state).is_none() {
        return Err(no_run());
    }
    if ticket_index.trim().is_empty() || profession.trim().is_empty() {
        return Err(RuleError::bad_request("参数不完整"));
    }
    let Some(mut inventory) = state.get(&["rlv2", "current", "inventory"]) else {
        return Err(no_run());
    };
    let Some(recruit) = inventory.get_mut("recruit").and_then(Value::as_object_mut) else {
        return Err(RuleError::bad_request(format!("招募券不存在：{ticket_index}")));
    };
    let Some(ticket) = recruit.get_mut(ticket_index) else {
        return Err(RuleError::bad_request(format!("招募券不存在：{ticket_index}")));
    };
    if !ticket.is_object() {
        return Err(RuleError::bad_request(format!("招募券不存在：{ticket_index}")));
    }
    let mut assist = Map::new();
    assist.insert(profession.to_string(), json!([]));
    let new_assist = Value::Object(assist);
    if ticket.get("assistList") == Some(&new_assist) {
        return Ok(false);
    }
    if let Some(obj) = ticket.as_object_mut() {
        obj.insert("assistList".into(), new_assist);
    }
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

/// 招募助战干员（/rlv2/recruitAssistChar）。
///
/// 官方成功路径需要好友助战干员的完整快照（社交数据，见 docs/research/rlv2-node-events.md
/// §assist），本仓社交数据未接入 → 按 Lead 批准口径 400 fail-closed，零变更。
pub fn recruit_assist_char(
    state: &mut PlayerState,
    _ticket_index: &str,
    _profession: &str,
    _assist_uid: &str,
    _assist_char_id: &str,
) -> Result<bool, RuleError> {
    if current_theme(state).is_none() {
        return Err(no_run());
    }
    Err(RuleError::bad_request("社交数据未接入，暂时无法使用助战干员"))
}

/// 内容包 taskData 里任务的 rewardSceneId（未收录返回 None）。
fn task_reward_scene(detail: &Record<'_>, mission_id: &str) -> Option<String> {
    let list = detail.list("TaskData")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        if entry.str("Key") != Some(mission_id) {
            continue;
        }
        let scene = entry.table("Value")?.str("RewardSceneId")?;
        if scene.is_empty() {
            return None;
        }
        return Some(scene.to_string());
    }
    None
}

/// 任务奖励场景内容（官方 scene_ro2_taskreward3_enter 形状，见模块 WEAK）。
fn task_reward_scene_content(detail: &Record<'_>, scene_id: &str, rng_seed: u64) -> Value {
    let base = scene_id.strip_prefix("scene_").unwrap_or(scene_id);
    let base = base.strip_suffix("_enter").unwrap_or(base);
    let mut stems = vec![base.to_string()];
    let trimmed = base
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches('_')
        .to_string();
    if !trimmed.is_empty() && trimmed != base {
        stems.push(trimmed);
    }
    let mut candidates: Vec<String> = Vec::new();
    for stem in &stems {
        let prefix = format!("choice_{stem}_");
        if let Some(list) = detail.list("Choices") {
            for i in 0..list.len() {
                let Some(entry) = list.table(i) else {
                    continue;
                };
                let Some(id) = entry.str("Key") else {
                    continue;
                };
                if !id.starts_with(&prefix) {
                    continue;
                }
                let Some(value) = entry.table("Value") else {
                    continue;
                };
                if value.i64("Type").unwrap_or(0) != CHOICE_TYPE_TRADE {
                    continue;
                }
                if value.str("NextSceneId").unwrap_or_default().is_empty() {
                    continue;
                }
                candidates.push(id.to_string());
            }
        }
        if !candidates.is_empty() {
            break;
        }
    }
    candidates.sort();
    let mut choices = Map::new();
    let mut additional = Map::new();
    for id in pick_n(rng_seed, &candidates, TASK_REWARD_CHOICES) {
        choices.insert(id.clone(), json!(1));
        additional.insert(id, json!({ "rewards": [] }));
    }
    if choices.is_empty() {
        choices.insert("choice_leave".into(), json!(1));
        additional.insert("choice_leave".into(), json!({ "rewards": [] }));
    }
    json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
        "independent": true,
    })
}

fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get(&["rlv2", "current", "game", "theme"])
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|theme| !theme.is_empty())
}

fn next_event_index(state: &mut PlayerState) -> Result<i64, RuleError> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current + 1)?;
    Ok(current)
}

fn event_seq_from_pending(state: &mut PlayerState) -> Option<i64> {
    let pending = state.get(&["rlv2", "current", "player", "pending"])?;
    let max = pending
        .as_array()?
        .iter()
        .filter_map(|event| event.get("index").and_then(Value::as_str))
        .filter_map(|index| index.strip_prefix("e_"))
        .filter_map(|digits| digits.parse::<i64>().ok())
        .max()?;
    Some(max + 1)
}

fn set_event_seq(state: &mut PlayerState, value: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], value)?;
    Ok(())
}

/// 确定性种子（FNV-1a）：now + theme + select；实时与 WAL 重放用同一 now ⇒ 同一结果。
fn seed(now: i64, theme: &str, select: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        theme.as_bytes(),
        select.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

/// 从候选里按确定性顺序取 n 个不重复项（Fisher-Yates）。
fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    let mut rng = SeededRng::new(rng_seed);
    for i in (1..pool.len()).rev() {
        let j = (rng.next_f64() * (i + 1) as f64) as usize;
        pool.swap(i, j.min(i));
    }
    pool.truncate(n.min(pool.len()));
    pool
}
