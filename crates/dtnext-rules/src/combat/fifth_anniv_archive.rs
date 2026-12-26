use dtnext_data::List;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_state as rank;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::activity_checkin::year5;
use crate::battle::COMPLETE_STATE;
use crate::fifth_anniv::{check_open, Rewards};
use crate::PlayerEdit;
use crate::grant::{grant_rewards, grant_rewards_with_chars};

const TOPIC: &str = "mission_archive_main_14";
const ARCHIVE_PATH: &[&str] = &["mainline", "charVoiceRecord", TOPIC];
const ENTRY_STAGE: &str = "st_14-03";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const CLAIMED: i64 = 2;

fn topic(package: &Package) -> Option<Record<'_>> {
    package
        .record(ACTIVITY_TABLE, "MissionArchives", TOPIC)
        .filter(|row| row.str("TopicId") == Some(TOPIC))
}

fn released(package: &Package, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, year5::ID)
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
) -> RuleResult<Option<Map<String, Value>>> {
    let cleared = rank(state, ENTRY_STAGE) >= 2;
    let mut archive = match state.get(ARCHIVE_PATH) {
        Some(Value::Object(archive)) => archive,
        None if cleared || released(package, now) => Map::new(),
        None => return Ok(None),
        _ => return Err(RuleError::internal("尘封密室存档无效")),
    };
    let entered = archive.field_bool("confirmEnterReward") == Some(true);
    let opened = cleared || entered || archive.field_bool("isOpen") == Some(true);
    archive.insert("isOpen".to_owned(), json!(opened));
    archive.insert("confirmEnterReward".to_owned(), json!(entered));
    let nodes = archive
        .entry("nodes".to_owned())
        .or_insert_with(|| Value::Object(Map::new())).as_object_mut().or_internal("尘封密室节点存档无效")?;
    let definitions = topic.list("Nodes").or_internal("尘封密室节点配置缺失")?;
    let missions = if opened {
        super::fifth_anniv_explore::completed_missions(state, package)
    } else {
        0
    };
    for index in 0..definitions.len() {
        let id = definitions
            .table(index).and_then(|node| node.str("NodeId")).or_internal("尘封密室节点配置无效")?;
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if let Some(topic) = topic(package) {
        if let Some(archive) = archive_state(state, package, now, topic)? {
            state.set_value(ARCHIVE_PATH, Value::Object(archive))?;
        }
    }
    Ok(())
}

fn clip_character(node: Record<'_>) -> RuleResult<&str> {
    node.list("Clips")
        .and_then(|clips| clips.table(0))
        .and_then(|clip| clip.str("CharId")).filter(|id| !id.is_empty()).or_internal("尘封密室干员配置缺失")
}

fn update_archive<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    topic_id: &str,
    claim: impl FnOnce(&mut PlayerState, &mut Map<String, Value>, List<'_>, bool) -> RuleResult<Vec<T>>,
) -> RuleResult<Rewards<T>> {
    let state = player.state;
    check_open(state, package, now, true)?;
    RuleError::reject_if(topic_id.is_empty(), "缺少尘封密室 topicId")?;
    RuleError::reject_if(topic_id != TOPIC, "未知的尘封密室主题")?;
    let topic = topic(package).or_bad_request("尘封密室未开放")?;
    let mut draft = state.fork();
    let mut archive = archive_state(&mut draft, package, now, topic)?
        .filter(|archive| archive.field_bool("isOpen") == Some(true))
        .or_bad_request("尘封密室尚未解锁")?;
    let definitions = topic.list("Nodes").or_internal("尘封密室节点配置缺失")?;
    let entered = archive.field_bool("confirmEnterReward") == Some(true);
    let reward = claim(&mut draft, &mut archive, definitions, entered)?;
    draft.set_value(ARCHIVE_PATH, Value::Object(archive))?;
    *state = draft;
    Ok(Rewards { reward })
}

pub struct ArchiveEnter {
    pub topic_id: String,
}

pub fn archive_enter(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArchiveEnter,
) -> RuleResult<Rewards<Value>> {
    update_archive(player, package, now, &command.topic_id, |draft, archive, definitions, entered| {
        if entered {
            return Ok(Vec::new());
        }
        let node = definitions.table(0).or_internal("尘封密室入口奖励配置缺失")?;
        let bundle = RewardBundle::new(clip_character(node)?, 1, "CHAR");
        let result = grant_rewards_with_chars(draft, package, now, &[bundle])?;
        archive.insert("confirmEnterReward".to_owned(), json!(true));
        Ok(result.reward_items)
    })
}

pub struct ArchiveClaim {
    pub topic_id: String,
    pub node_id: String,
}

pub fn archive_claim(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArchiveClaim,
) -> RuleResult<Rewards<GrantedItem>> {
    let node_id = command.node_id.as_str();
    update_archive(player, package, now, &command.topic_id, |draft, archive, definitions, entered| {
        RuleError::reject_if(node_id.is_empty(), "缺少尘封密室 nodeId")?;
        let node = definitions.records()
            .find(|node| node.str("NodeId") == Some(node_id))
            .or_bad_request("未知的尘封密室节点")?;
        let status = archive
            .get_mut("nodes")
            .and_then(|nodes| nodes.get_mut(node_id)).or_internal("尘封密室节点状态缺失")?;
        match status.as_i64() {
            Some(CLAIMED) => Ok(Vec::new()),
            Some(UNLOCKED) if entered => {
                let character = clip_character(node)?;
                let token = package
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, character)
                    .and_then(|character| character.str("PotentialItemId"))
                    .filter(|token| {
                        dtnext_rules_core::item::item_type_name(package, token).as_deref()
                            == Some("MATERIAL")
                    }).or_internal("尘封密室信物配置缺失")?;
                let items = grant_rewards(
                    draft,
                    Some(package),
                    now,
                    &[RewardBundle::new(token, 1, "MATERIAL")],
                )?;
                *status = json!(CLAIMED);
                Ok(items)
            }
            _ => Err(RuleError::bad_request("尘封密室节点尚不可领取")),
        }
    })
}
