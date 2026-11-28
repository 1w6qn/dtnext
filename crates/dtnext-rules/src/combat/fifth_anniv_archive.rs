//! EP14 尘封密室的开放状态和一次性奖励。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::activity_checkin::year5;
use crate::battle::COMPLETE_STATE;
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::grant::{grant_rewards, grant_rewards_with_chars, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const ENTRY_PATH: &str = "/mainline/enterCharVoiceRecord";
pub const CLAIM_PATH: &str = "/mainline/confirmCharVoiceRecordReward";

const TOPIC: &str = "mission_archive_main_14";
const ARCHIVE_PATH: &[&str] = &["mainline", "charVoiceRecord", TOPIC];
const ENTRY_STAGE: &str = "st_14-03";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const CLAIMED: i64 = 2;

fn topic(package: &Package) -> Option<Record<'_>> {
    package
        .record("activity_table", "MissionArchives", TOPIC)
        .filter(|row| row.str("TopicId") == Some(TOPIC))
}

fn rank(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn released(package: &Package, now: i64) -> bool {
    package
        .record("activity_table", "BasicInfo", year5::ID)
        .and_then(|activity| activity.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

fn node_requirement_met(state: &mut PlayerState, node_id: &str, missions: usize) -> bool {
    // 内容包仅有条件描述。EG-6 依据剧情通关，牛关解锁不等于已观看。
    match node_id {
        "main_node_1" => rank(state, "hard_14-01") >= COMPLETE_STATE,
        "main_node_2" => rank(state, "hard_14-02") >= COMPLETE_STATE,
        "main_node_3" => missions >= 5,
        "main_node_4" => missions >= 15,
        "main_node_5" => rank(state, "spst_14-01") >= 2,
        _ => false,
    }
}

fn archive_state(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    topic: Record<'_>,
) -> Result<Option<Map<String, Value>>, RuleError> {
    let cleared = rank(state, ENTRY_STAGE) >= 2;
    let mut archive = match state.get(ARCHIVE_PATH) {
        Some(Value::Object(archive)) => archive,
        None if cleared || released(package, now) => Map::new(),
        None => return Ok(None),
        _ => return Err(RuleError::internal("尘封密室存档无效")),
    };
    let entered = archive.get("confirmEnterReward").and_then(Value::as_bool) == Some(true);
    let opened = cleared || entered || archive.get("isOpen").and_then(Value::as_bool) == Some(true);
    archive.insert("isOpen".to_owned(), json!(opened));
    archive.insert("confirmEnterReward".to_owned(), json!(entered));
    let nodes = archive
        .entry("nodes".to_owned())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("尘封密室节点存档无效"))?;
    let definitions = topic
        .list("Nodes")
        .ok_or_else(|| RuleError::internal("尘封密室节点配置缺失"))?;
    let missions = if opened {
        crate::fifth_anniv_explore::completed_missions(state, package)
    } else {
        0
    };
    for index in 0..definitions.len() {
        let id = definitions
            .table(index)
            .and_then(|node| node.str("NodeId"))
            .ok_or_else(|| RuleError::internal("尘封密室节点配置无效"))?;
        let previous = nodes.get(id).and_then(Value::as_i64).unwrap_or(LOCKED);
        let status = match previous {
            CLAIMED => CLAIMED,
            UNLOCKED => UNLOCKED,
            _ if opened && node_requirement_met(state, id, missions) => UNLOCKED,
            _ => LOCKED,
        };
        nodes.insert(id.to_owned(), json!(status));
    }
    Ok(Some(archive))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if let Some(topic) = topic(package) {
        if let Some(archive) = archive_state(state, package, now, topic)? {
            state.set_value(ARCHIVE_PATH, Value::Object(archive))?;
        }
    }
    Ok(())
}

fn request_id<'a>(body: &'a Value, field: &str) -> Result<&'a str, RuleError> {
    body.get(field)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少尘封密室 {field}")))
}

fn clip_character(node: Record<'_>) -> Result<&str, RuleError> {
    node.list("Clips")
        .and_then(|clips| clips.table(0))
        .and_then(|clip| clip.str("CharId"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("尘封密室干员配置缺失"))
}

pub fn handle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    path: &str,
    body: &Value,
) -> Result<Value, RuleError> {
    if request_id(body, "topicId")? != TOPIC {
        return Err(RuleError::bad_request("未知的尘封密室主题"));
    }
    let topic = topic(package).ok_or_else(|| RuleError::bad_request("尘封密室未开放"))?;
    let mut draft = state.fork();
    let mut archive = archive_state(&mut draft, package, now, topic)?
        .filter(|archive| archive.get("isOpen").and_then(Value::as_bool) == Some(true))
        .ok_or_else(|| RuleError::bad_request("尘封密室尚未解锁"))?;
    let definitions = topic
        .list("Nodes")
        .ok_or_else(|| RuleError::internal("尘封密室节点配置缺失"))?;
    let entered = archive.get("confirmEnterReward").and_then(Value::as_bool) == Some(true);
    let reward = match path {
        ENTRY_PATH if entered => Vec::new(),
        ENTRY_PATH => {
            let node = definitions
                .table(0)
                .ok_or_else(|| RuleError::internal("尘封密室入口奖励配置缺失"))?;
            let bundle = RewardBundle::new(clip_character(node)?, 1, "CHAR");
            let result = grant_rewards_with_chars(&mut draft, package, now, &[bundle])?;
            archive.insert("confirmEnterReward".to_owned(), json!(true));
            result.reward_items
        }
        CLAIM_PATH => {
            let node_id = request_id(body, "nodeId")?;
            let node = (0..definitions.len())
                .filter_map(|index| definitions.table(index))
                .find(|node| node.str("NodeId") == Some(node_id))
                .ok_or_else(|| RuleError::bad_request("未知的尘封密室节点"))?;
            let status = archive
                .get_mut("nodes")
                .and_then(|nodes| nodes.get_mut(node_id))
                .ok_or_else(|| RuleError::internal("尘封密室节点状态缺失"))?;
            match status.as_i64() {
                Some(CLAIMED) => Vec::new(),
                Some(UNLOCKED) if entered => {
                    let character = clip_character(node)?;
                    let token = package
                        .record(CHARACTER_TABLE, CHARS_CONTAINER, character)
                        .and_then(|character| character.str("PotentialItemId"))
                        .filter(|token| {
                            crate::item::item_type_name(package, token).as_deref()
                                == Some("MATERIAL")
                        })
                        .ok_or_else(|| RuleError::internal("尘封密室信物配置缺失"))?;
                    let items = grant_rewards(
                        &mut draft,
                        Some(package),
                        now,
                        &[RewardBundle::new(token, 1, "MATERIAL")],
                    )?;
                    *status = json!(CLAIMED);
                    items.iter().map(GrantedItem::to_json).collect()
                }
                _ => return Err(RuleError::bad_request("尘封密室节点尚不可领取")),
            }
        }
        _ => return Err(RuleError::bad_request("未知的尘封密室操作")),
    };
    draft.set_value(ARCHIVE_PATH, Value::Object(archive))?;
    *state = draft;
    Ok(json!({ "reward": reward }))
}
