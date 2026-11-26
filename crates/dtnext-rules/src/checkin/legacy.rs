//! 旧团队收集奖励日志的重放规则。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::grant::{RewardBundle, grant_rewards};
use crate::{GrantedItem, RuleError};

pub const HANDBOOK_INFO_TABLE: &str = "handbook_info_table";
pub const TEAM_MISSION_CONTAINER: &str = "TeamMissionList";
pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARACTERS_CONTAINER: &str = "Characters";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

fn enum_type(package: &Package, ty: i64) -> String {
    package
        .enum_name(ITEM_TYPE_ENUM, ty)
        .unwrap_or("MATERIAL")
        .to_string()
}

fn bundle_of(package: &Package, bundle: Record<'_>) -> RewardBundle {
    RewardBundle {
        id: bundle.str("Id").unwrap_or("").to_string(),
        count: bundle.i64("Count").unwrap_or(0),
        item_type: enum_type(package, bundle.i64("Type").unwrap_or(0)),
    }
}

pub fn team_collection_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(mission) = package.record(HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER, reward_id)
    else {
        return Ok(Vec::new());
    };
    let Some(need) = mission.i64("FavorPoint") else {
        return Ok(Vec::new());
    };
    let power_id = mission.str("PowerId").unwrap_or("");
    if power_id.is_empty() {
        return Ok(Vec::new());
    }
    let Some(item) = mission.table("Item") else {
        return Ok(Vec::new());
    };
    let reward = bundle_of(package, item);
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(Vec::new());
    }

    let mut collection = match state.get(&["collectionReward"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let team = collection
        .entry("team".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !team.is_object() {
        *team = Value::Object(Map::new());
    }
    let team = team.as_object_mut().expect("ensured object");
    if team.contains_key(reward_id) {
        return Ok(Vec::new());
    }

    let total = favor_total(state, package, power_id);
    if total < need {
        return Ok(Vec::new());
    }

    team.insert(reward_id.to_string(), Value::from(1));
    state.set_value(&["collectionReward"], Value::Object(collection))?;
    grant_rewards(state, Some(package), now, &[reward])
}

/// 某势力已收集干员的信赖点数合计（charId 去重取最大值，与参考实现同口径）。
fn favor_total(state: &mut PlayerState, package: &Package, power_id: &str) -> i64 {
    let Some(char_keys) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut best: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for inst in char_keys {
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let favor = state
            .get_i64(&["troop", "chars", inst.as_str(), "favorPoint"])
            .unwrap_or(0);
        best.entry(char_id)
            .and_modify(|value| *value = (*value).max(favor))
            .or_insert(favor);
    }
    let mut total = 0;
    for (char_id, favor) in best {
        if belongs_to_power(package, &char_id, power_id) {
            total += favor;
        }
    }
    total
}

fn belongs_to_power(package: &Package, char_id: &str, power_id: &str) -> bool {
    let Some(record) = package.record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id) else {
        return false;
    };
    for field in ["NationId", "GroupId", "TeamId"] {
        if record.str(field) == Some(power_id) {
            return true;
        }
    }
    if let Some(power) = record.table("MainPower") {
        for field in ["NationId", "GroupId", "TeamId"] {
            if power.str(field) == Some(power_id) {
                return true;
            }
        }
    }
    false
}
