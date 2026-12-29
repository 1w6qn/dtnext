use dtnext_rules_core::prelude::*;

use super::rewards::{Rewards, PROTOCOL};
use super::{ensure_obj_child, json_i64, progress, CrisisTables, Rules, Season};

pub(super) fn update_rank(root: &mut Value, rules: &Rules, map_id: &str, score: i64) {
    let rank = rules
        .ranks
        .iter()
        .filter(|(_, rule)| score >= rule.unlock_point)
        .map(|(&level, _)| level)
        .next_back()
        .unwrap_or(0);
    let map = ensure_obj_child(&mut root["map"], map_id);
    map["rank"] = json!(json_i64(map, "rank").max(rank));
    if map.get("confirmed").is_none() {
        map["confirmed"] = json!(0);
    }
}

pub fn v1_unlock_map_rank_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    requested: Option<i64>,
) -> RuleResult<Vec<RewardBundle>> {
    let season = Season::enter(state, tables, now)?;
    let known = [
        &season.data["trainingInfo"]["stages"],
        &season.info["stages"],
    ]
    .into_iter()
    .flat_map(|stages| stages.object_values())
    .any(|stage| stage["mapId"].as_str() == Some(map_id));
    RuleError::reject_if(
        !known || map_id.is_empty(),
        "危机合约 V1 地图不属于当前目录",
    )?;
    let mut root = progress::read(state, season.id, false);
    let Some(level) = next_level(&root["map"][map_id], requested)? else {
        return Ok(Vec::new());
    };
    let rule = season
        .rules
        .ranks
        .get(&level)
        .or_bad_request("危机合约 V1 地图等级未配置奖励")?;
    let allow_protocol = !season.id.is_empty() && season.rules.battle_open(now);
    let rewards = rule
        .rewards
        .iter()
        .filter(|reward| reward.id != PROTOCOL.0 || allow_protocol)
        .cloned();
    let items = Rewards::new(state, package, &mut root, &season).bundles(rewards)?;
    root["map"][map_id]["confirmed"] = json!(level);
    progress::store(state, &root)?;
    Ok(items)
}

fn next_level(map: &Value, requested: Option<i64>) -> RuleResult<Option<i64>> {
    let rank = map["rank"]
        .as_i64()
        .filter(|rank| (0..=3).contains(rank))
        .or_bad_request("危机合约 V1 地图等级尚未解锁")?;
    let confirmed = map["confirmed"]
        .as_i64()
        .filter(|confirmed| (0..=rank).contains(confirmed))
        .or_internal("危机合约 V1 地图确认等级非法")?;
    let level = requested.unwrap_or((confirmed + 1).min(rank));
    RuleError::reject_if(!(1..=rank).contains(&level), "危机合约 V1 地图等级尚未解锁")?;
    if level <= confirmed {
        return Ok(None);
    }
    RuleError::reject_if(level != confirmed + 1, "危机合约 V1 地图等级奖励须逐档领取")?;
    Ok(Some(level))
}
