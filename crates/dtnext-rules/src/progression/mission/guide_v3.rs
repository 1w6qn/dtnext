use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    mission_node, stage_state, state_path, write_mission_node, MissionOutcome,
    MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED,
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

struct GuideMission {
    id: String,
    required: bool,
    jump_type: i64,
    place: String,
    description: String,
}

struct GuideGroup {
    id: String,
    missions: Vec<GuideMission>,
}

struct GuideData {
    groups: Vec<GuideGroup>,
    active: [Value; 2],
    locked: [Value; 2],
    progress: [Vec<u8>; 2],
}

impl GuideData {
    fn load(data: Record<'_>) -> Self {
        let missions = records(data, "MissionData");
        let mut groups = Vec::new();
        for group in records(data, "MissionGroupData") {
            let Some(id) = group.str("Id") else { continue };
            let members = missions
                .iter()
                .filter(|row| row.str("MissionGroup") == Some(id))
                .filter_map(|row| {
                    Some(GuideMission {
                        id: row.str("Id")?.to_owned(),
                        required: row.i64("OpenServerMissionType").unwrap_or(0) == 0,
                        jump_type: row.i64("JumpType").unwrap_or(0),
                        place: row.str("JumpPlace").unwrap_or("").to_owned(),
                        description: row.str("Description").unwrap_or("").to_owned(),
                    })
                })
                .collect();
            groups.push(GuideGroup {
                id: id.to_owned(),
                missions: members,
            });
        }
        let active = [0, 1].map(|value| mission_node(MISSION_STATE_ACTIVE, 1, value));
        let progress = active.each_ref().map(|node| {
            serde_json::to_vec(&node["progress"]).expect("numeric guide progress")
        });
        Self {
            groups,
            active,
            progress,
            locked: [0, 1].map(|value| mission_node(MISSION_STATE_LOCKED, 1, value)),
        }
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
    let Some(chars) = state.object_rows(&["troop", "chars"]) else {
        return false;
    };
    if chars.len() < count as usize {
        return false;
    }
    let obtained = chars
        .filter(|(_, character)| {
            if let Some(rank) = rank {
                return character.get_i64("mainSkillLvl").unwrap_or(0) >= rank;
            }
            let current_phase = character.get_i64("evolvePhase").unwrap_or(0);
            let current_level = character.get_i64("level").unwrap_or(0);
            if let Some((phase, level)) = phase {
                current_phase > phase || current_phase == phase && current_level >= level
            } else {
                base_level.is_some_and(|level| {
                    current_level >= level
                        || current_phase > 0
                            && character
                                .get_str("charId")
                                .and_then(|id| package.record("character_table", "Characters", &id))
                                .and_then(|record| record.list("Phases"))
                                .is_some_and(|phases| {
                                    (0..(current_phase as usize).min(phases.len())).any(|phase| {
                                        phases
                                            .table(phase)
                                            .and_then(|phase| phase.i64("MaxLevel"))
                                            .is_some_and(|max_level| max_level >= level)
                                    })
                                })
                })
            }
        })
        .take(count as usize)
        .count();
    obtained >= count as usize
}

fn resource_done(state: &mut PlayerState, package: &Package, description: &str) -> bool {
    let chip_stage = description.contains("芯片关");
    let difficulty = number_after(description, "难度");
    let Some(mut stages) = state.object_rows(&["dungeon", "stages"]) else {
        return false;
    };
    stages.any(|(id, row)| {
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
        matching && row.get_i64("state").is_some_and(|rank| rank >= 2)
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
            .object_rows(&["troop", "chars"])
            .is_some_and(|mut chars| {
                chars.any(|(_, row)| {
                    crate::progression::highest_specialization(&row).is_some_and(|level| level > 0)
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

fn completed(state: &mut PlayerState, package: &Package, definition: &GuideMission) -> bool {
    let place = definition.place.as_str();
    let description = definition.description.as_str();
    // V3 的任务定义只有跳转类型及说明，没有旧任务表的 Template/Param。
    match definition.jump_type {
        0 => number_after(description, "博士等级达到").is_some_and(|level| {
            state
                .get_i64(&["status", "level"])
                .is_some_and(|current| current >= level)
        }),
        1 if description.contains("突袭模式") => {
            let Some(mut stages) = state.object_rows(&["dungeon", "stages"]) else {
                return false;
            };
            stages.any(|(id, row)| {
                id.starts_with("main_00-")
                    && id.ends_with("#f#")
                    && row.get_i64("state").is_some_and(|rank| rank >= 2)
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
    let guide = package.cached_projection(|| GuideData::load(data));
    let mut touched = 0;
    let mut group_open = true;
    for group in &guide.groups {
        if group_open {
            touched += usize::from(state.set_i64(&["mission", "missionGroups", &group.id], 1)?);
        }
        let (phase, nodes) = if group_open {
            (MISSION_STATE_ACTIVE, &guide.active)
        } else {
            (MISSION_STATE_LOCKED, &guide.locked)
        };
        let mut group_done = true;
        for mission in &group.missions {
            let path = state_path(BUCKET, &mission.id);
            let row = state.object_row(&path);
            let current = row.as_ref().and_then(|row| row.get_i64("state"));
            if current == Some(MISSION_STATE_CLAIMED) {
                continue;
            }
            group_done &= !mission.required;
            // 只跳过形状完全相同的节点。额外字段、旧进度格式仍按原值比较和修复。
            let known = row.as_ref().and_then(|row| row.array_json("progress"))
                .and_then(|raw| guide.progress.iter().position(|progress| progress == raw));
            if let Some(value) = known.filter(|_| current == Some(phase)) {
                if state.object_len(&path) == Some(2) {
                    if value == 0 && group_open && completed(state, package, mission) {
                        state.set_value(&path, nodes[1].clone())?;
                        touched += 1;
                    }
                    continue;
                }
            }
            let node = state.get(&path);
            let fulfilled = node
                .as_ref()
                .and_then(|node| node.pointer("/progress/0/value"))
                .and_then(Value::as_i64)
                .is_some_and(|value| value >= 1);
            let done = fulfilled || group_open && completed(state, package, mission);
            let next = &nodes[usize::from(done)];
            if node.as_ref() != Some(next) {
                state.set_value(&path, next.clone())?;
                touched += 1;
            }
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
    write_mission_node(&mut prepared, BUCKET, id, MISSION_STATE_CLAIMED, 1, 1)?;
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
