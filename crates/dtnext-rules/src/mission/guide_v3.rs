use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    stage_state, state_of, write_node, MissionDef, MissionOutcome, MISSION_STATE_ACTIVE,
    MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED,
};
use crate::grant::{merge_items, RewardBundle};
use crate::open_server::v3;
use crate::{GrantedItem, RuleError};

pub(super) const BUCKET: &str = "GUIDE_V3";
const POINT_TYPE: &str = "OPEN_SERVER_CREDIT";

fn records<'a>(data: Record<'a>, field: &str) -> Vec<Record<'a>> {
    let Some(entries) = data.list(field) else {
        return Vec::new();
    };
    let mut records: Vec<_> = (0..entries.len())
        .filter_map(|index| entries.table(index))
        .filter_map(|item| item.table("Value"))
        .collect();
    records.sort_by_key(|item| (item.i64("SortId").unwrap_or(0), item.str("Id")));
    records
}

fn node_meta(id: &str) -> MissionDef {
    MissionDef {
        id: id.to_string(),
        ty: BUCKET.to_string(),
        ..MissionDef::default()
    }
}

fn number_after(description: &str, term: &str) -> Option<i64> {
    let tail = description.split_once(term)?.1.trim_start();
    let end = tail
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(tail.len());
    tail[..end].parse().ok()
}

fn character_done(state: &mut PlayerState, package: &Package, description: &str) -> bool {
    let Some(count) = number_after(description, "任意") else {
        return false;
    };
    let rank = number_after(description, "Rank");
    let phase = description.rsplit_once("精英").and_then(|(_, tail)| {
        let (phase, level) = tail.split_once("阶段")?;
        let level = level.strip_suffix("级")?;
        Some((phase.parse::<i64>().ok()?, level.parse::<i64>().ok()?))
    });
    let base_level = number_after(description, "等级提升至");
    let Some(Value::Object(chars)) = state.get(&["troop", "chars"]) else {
        return false;
    };
    let obtained = chars
        .values()
        .filter(|character| {
            let current_rank = character
                .get("mainSkillLvl")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let current_phase = character
                .get("evolvePhase")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let current_level = character.get("level").and_then(Value::as_i64).unwrap_or(0);
            if let Some(rank) = rank {
                current_rank >= rank
            } else if let Some((phase, level)) = phase {
                current_phase > phase || current_phase == phase && current_level >= level
            } else {
                base_level.is_some_and(|level| {
                    current_level >= level
                        || character
                            .get("charId")
                            .and_then(Value::as_str)
                            .and_then(|id| package.record("character_table", "Characters", id))
                            .and_then(|record| record.list("Phases"))
                            .is_some_and(|phases| {
                                (0..(current_phase.max(0) as usize).min(phases.len())).any(
                                    |phase| {
                                        phases
                                            .table(phase)
                                            .and_then(|phase| phase.i64("MaxLevel"))
                                            .is_some_and(|max_level| max_level >= level)
                                    },
                                )
                            })
                })
            }
        })
        .count();
    obtained >= count as usize
}

fn resource_done(state: &mut PlayerState, package: &Package, description: &str) -> bool {
    let chip_stage = description.contains("芯片关");
    let difficulty = number_after(description, "难度");
    let Some(stage_ids) = state.object_keys(&["dungeon", "stages"]) else {
        return false;
    };
    stage_ids.iter().any(|id| {
        let matching = if chip_stage {
            id.starts_with("pro_")
        } else {
            difficulty.is_some_and(|difficulty| {
                (id.starts_with("wk_") || id.starts_with("pro_"))
                    && package
                        .record("stage_table", "Stages", id)
                        .and_then(|stage| stage.i64("DailyStageDifficulty"))
                        == Some(difficulty)
            })
        };
        matching && stage_state(state, id) >= 2
    })
}

fn exchange_done(state: &mut PlayerState) -> bool {
    ["LS", "HS", "CLASSIC", "ES"].iter().any(|store| {
        state
            .get(&["shop", store, "info"])
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|goods| {
                goods.iter().any(|good| {
                    good.get("count")
                        .and_then(Value::as_i64)
                        .is_some_and(|count| count > 0)
                })
            })
    })
}

fn building_done(state: &mut PlayerState, description: &str) -> bool {
    if let Some(level) = number_after(description, "中枢升级至LV.") {
        return state
            .get(&["building", "roomSlots"])
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|rooms| {
                rooms.values().any(|room| {
                    room.get("roomId").and_then(Value::as_str) == Some("CONTROL")
                        && room
                            .get("level")
                            .and_then(Value::as_i64)
                            .is_some_and(|value| value >= level)
                })
            });
    }
    description.contains("专精")
        && state
            .get(&["troop", "chars"])
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|chars| {
                chars.values().any(|character| {
                    character
                        .get("skills")
                        .and_then(Value::as_array)
                        .is_some_and(|skills| {
                            skills.iter().any(|skill| {
                                skill
                                    .get("specializeLevel")
                                    .and_then(Value::as_i64)
                                    .is_some_and(|level| level > 0)
                            })
                        })
                })
            })
}

fn annihilation_done(
    state: &mut PlayerState,
    package: &Package,
    place: &str,
    description: &str,
) -> bool {
    if let Some(kills) = number_after(description, "单次歼灭") {
        return state
            .get_i64(&["campaignsV2", "instances", place, "maxKills"])
            .is_some_and(|count| count >= kills);
    }
    description.contains("全部进度奖励")
        && state
            .get(&["campaignsV2", "instances"])
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|instances| {
                instances.iter().any(|(id, instance)| {
                    let count = package
                        .record("campaign_table", "Campaigns", id)
                        .and_then(|stage| stage.list("BreakLadders"))
                        .map_or(0, |ladders| ladders.len());
                    count > 0
                        && instance
                            .get("rewardStatus")
                            .and_then(Value::as_array)
                            .is_some_and(|claimed| {
                                claimed.len() >= count
                                    && claimed[..count]
                                        .iter()
                                        .all(|value| value.as_i64() == Some(1))
                            })
                })
            })
}

fn completed(state: &mut PlayerState, package: &Package, definition: Record<'_>) -> bool {
    let place = definition.str("JumpPlace").unwrap_or("");
    let description = definition.str("Description").unwrap_or("");
    // V3 的任务定义只有跳转类型及说明，没有旧任务表的 Template/Param。
    match definition.i64("JumpType").unwrap_or(0) {
        0 => number_after(description, "博士等级达到").is_some_and(|level| {
            state
                .get_i64(&["status", "level"])
                .is_some_and(|current| current >= level)
        }),
        1 if description.contains("突袭模式") => {
            let Some(stages) = state.object_keys(&["dungeon", "stages"]) else {
                return false;
            };
            stages.iter().any(|id| {
                id.starts_with("main_00-") && id.ends_with("#f#") && stage_state(state, id) >= 2
            })
        }
        1 => stage_state(state, place) >= 2,
        2 => character_done(state, package, description),
        3 => resource_done(state, package, description),
        4 => place == "LQCSHOP" && exchange_done(state),
        5 => building_done(state, description),
        6 => annihilation_done(state, package, place, description),
        _ => false,
    }
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let Some(data) = v3::available_data(state, package, now) else {
        return Ok(0);
    };
    let missions = records(data, "MissionData");
    let mut touched = 0;
    let mut group_open = true;
    for group in records(data, "MissionGroupData") {
        let Some(group_id) = group.str("Id") else {
            continue;
        };
        if group_open {
            touched += usize::from(state.set_i64(&["mission", "missionGroups", group_id], 1)?);
        }
        let mut group_done = true;
        for &mission in missions
            .iter()
            .filter(|mission| mission.str("MissionGroup") == Some(group_id))
        {
            let Some(id) = mission.str("Id") else {
                continue;
            };
            if state_of(state, BUCKET, id) == MISSION_STATE_CLAIMED {
                continue;
            }
            if mission.i64("OpenServerMissionType").unwrap_or(0) == 0 {
                group_done = false;
            }
            let node = state.get(&["mission", "missions", BUCKET, id]);
            let fulfilled = node
                .as_ref()
                .and_then(|node| node.pointer("/progress/0/value"))
                .and_then(Value::as_i64)
                .is_some_and(|value| value >= 1);
            let phase = if group_open {
                MISSION_STATE_ACTIVE
            } else {
                MISSION_STATE_LOCKED
            };
            let value = i64::from(fulfilled || group_open && completed(state, package, mission));
            touched += usize::from(write_node(state, &node_meta(id), phase, 1, value)?);
        }
        group_open &= group_done;
    }
    Ok(touched)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let Some(definition) = v3::available_data(state, package, now)
        .and_then(|data| v3::lookup(data, "MissionData", id))
    else {
        return Ok(());
    };
    refresh(state, package, now)?;
    let Some(node) = state.get(&["mission", "missions", BUCKET, id]) else {
        return Ok(());
    };
    if node.get("state").and_then(Value::as_i64) != Some(MISSION_STATE_ACTIVE)
        || node.pointer("/progress/0/value").and_then(Value::as_i64) != Some(1)
    {
        return Ok(());
    }
    let rewards = definition
        .list("Rewards")
        .map(|list| RewardBundle::from_list(package, list))
        .filter(|rewards| !rewards.is_empty())
        .ok_or_else(|| RuleError::internal("见习任务奖励配置缺失"))?;
    let (points, rewards): (Vec<_>, Vec<_>) = rewards
        .into_iter()
        .partition(|reward| reward.id == v3::POINT_ITEM);
    let mut prepared = state.fork();
    v3::refresh_daily(&mut prepared, package, now)?;
    if !points.is_empty() {
        let previous = prepared.get_i64(v3::MILESTONE_POINTS).unwrap_or(0);
        let new_total = points.iter().fold(previous, |total, reward| {
            total.saturating_add(reward.count.max(0))
        });
        prepared.set_i64(v3::MILESTONE_POINTS, new_total)?;
    }
    let granted = if rewards.is_empty() {
        crate::grant::GrantOutcome::default()
    } else {
        v3::grant(&mut prepared, package, now, rewards)?
    };
    write_node(&mut prepared, &node_meta(id), MISSION_STATE_CLAIMED, 1, 1)?;
    refresh(&mut prepared, package, now)?;
    *state = prepared;
    for point in points {
        out.reward_items
            .push(json!({ "id": point.id, "type": POINT_TYPE, "count": point.count }));
        merge_items(
            &mut out.items,
            vec![GrantedItem {
                id: point.id,
                ty: POINT_TYPE.into(),
                count: point.count,
            }],
        );
    }
    out.reward_items.extend(granted.reward_items);
    merge_items(&mut out.items, granted.items);
    out.changed = true;
    Ok(())
}
