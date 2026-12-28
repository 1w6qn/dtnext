use super::{
    MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED, MissionOutcome,
    binary_progress, mission_node, stage_cleared, state_path, write_mission_node,
};
use crate::open_server::v3;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{GrantOutcome, merge_items};
use dtnext_rules_core::stage::{STAGE_TABLE, STAGES_CONTAINER};

pub(super) const BUCKET: &str = "GUIDE_V3";
const POINT_TYPE: &str = "OPEN_SERVER_CREDIT";

fn records<'a>(data: Record<'a>, field: &str) -> RuleResult<Vec<Record<'a>>> {
    let entries = data.list(field).or_internal("见习任务配置缺失")?;
    let mut records = (0..entries.len()).map(|index| {
        let row = entries.table(index).and_then(|entry| entry.table("Value"))
            .or_internal("见习任务配置条目无效")?;
        Ok((row.require_i64("SortId")?, row.require_str("Id")?, row))
    }).collect::<RuleResult<Vec<_>>>()?;
    records.sort_by_key(|(order, id, _)| (*order, *id));
    Ok(records.into_iter().map(|(_, _, row)| row).collect())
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
}

impl GuideData {
    fn load(data: Record<'_>) -> RuleResult<Self> {
        let missions = records(data, "MissionData")?;
        let mut groups = Vec::new();
        for group in records(data, "MissionGroupData")? {
            let id = group.require_str("Id")?;
            let mut members = Vec::new();
            for row in &missions {
                if row.require_str("MissionGroup")? != id {
                    continue;
                }
                let jump_type = row.require_enum_value("JumpType")?;
                let place = match jump_type {
                    1 | 4 | 6 => row.require_str("JumpPlace")?.to_owned(),
                    _ => String::new(),
                };
                members.push(GuideMission {
                    id: row.require_str("Id")?.to_owned(),
                    required: row.require_enum_value("OpenServerMissionType")? == 0,
                    jump_type,
                    place,
                    description: row.require_str("Description")?.to_owned(),
                });
            }
            groups.push(GuideGroup {
                id: id.to_owned(),
                missions: members,
            });
        }
        let active = [0, 1].map(|value| mission_node(MISSION_STATE_ACTIVE, 1, value));
        Ok(Self {
            groups,
            active,
            locked: [0, 1].map(|value| mission_node(MISSION_STATE_LOCKED, 1, value)),
        })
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
    let count = some_or!(number_after(description, "任意"), return false);
    let rank = number_after(description, "Rank");
    let phase = description.rsplit_once("精英").and_then(|(_, tail)| {
        let (phase, level) = tail.split_once("阶段")?;
        let level = level.strip_suffix("级")?;
        Some((phase.parse::<i64>().ok()?, level.parse::<i64>().ok()?))
    });
    let base_level = number_after(description, "等级提升至");
    let chars = some_or!(state.object_rows(&["troop", "chars"]), return false);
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
                                .and_then(|id| {
                                    package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id)
                                })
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

#[derive(Default)]
struct GuideStages {
    daily: std::collections::BTreeMap<i64, Vec<String>>,
    chips: Vec<String>,
    challenges: std::collections::BTreeMap<String, Vec<String>>,
}

impl GuideStages {
    fn load(package: &Package) -> Self {
        let mut out = Self::default();
        for (id, row) in package.records(STAGE_TABLE, STAGES_CONTAINER) {
            let Some(zone) = row.nonempty_str("ZoneId") else {
                continue;
            };
            match super::battle::stage_type(row) {
                Some("DAILY") => {
                    let kind = package
                        .record("zone_table", "WeeklyAdditionInfo", zone)
                        .and_then(|zone| v3::weekly_type(package, zone));
                    if !matches!(kind, Some("MATERIAL" | "SPECIAL" | "EVOLVE")) {
                        continue;
                    }
                    if kind == Some("EVOLVE") {
                        out.chips.push(id.to_owned());
                    }
                    if let Some(level) = row.i64("DailyStageDifficulty").filter(|n| *n > 0) {
                        out.daily.entry(level).or_default().push(id.to_owned());
                    }
                }
                Some("MAIN") => {
                    let Some(hard) = row.nonempty_str("HardStagedId").filter(|hard| *hard != id)
                    else {
                        continue;
                    };
                    if package
                        .record(STAGE_TABLE, STAGES_CONTAINER, hard)
                        .is_some_and(|target| {
                            target.str("ZoneId") == Some(zone)
                                && super::battle::stage_type(target) == Some("MAIN")
                        })
                    {
                        out.challenges
                            .entry(zone.to_owned())
                            .or_default()
                            .push(hard.to_owned());
                    }
                }
                _ => {}
            }
        }
        out
    }
}

fn resource_done(state: &mut PlayerState, package: &Package, description: &str) -> bool {
    let stages = package.cached_projection(|| GuideStages::load(package));
    let pool = if description == "通过任意芯片关，获得精英化所需芯片" {
        &stages.chips
    } else {
        let Some(level) = description
            .strip_prefix("在资源收集中通过任意难度")
            .and_then(|rest| rest.strip_suffix("的关卡"))
            .filter(|raw| !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|raw| raw.parse::<i64>().ok())
        else {
            return false;
        };
        let Some(pool) = stages.daily.get(&level) else {
            return false;
        };
        pool
    };
    pool.iter().any(|id| stage_cleared(state, id))
}

fn challenge_done(
    state: &mut PlayerState,
    package: &Package,
    place: &str,
    description: &str,
) -> bool {
    let Some(episode) = description
        .strip_prefix("在突袭模式下，通过主题曲EP")
        .and_then(|rest| rest.strip_suffix("任意关卡1次"))
        .filter(|raw| !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()))
    else {
        return false;
    };
    let Some(anchor) = package.record(STAGE_TABLE, STAGES_CONTAINER, place) else {
        return false;
    };
    if super::battle::stage_type(anchor) != Some("MAIN") {
        return false;
    }
    let Some(zone) = anchor.nonempty_str("ZoneId") else {
        return false;
    };
    let agrees = package
        .record("zone_table", "Zones", zone)
        .is_some_and(|row| {
            row.enum_name("Type", "enum__Torappu_ZoneType") == Some("MAINLINE")
                && row.str("ZoneNameTitleCurrent") == Some(episode)
        });
    agrees
        && package
            .cached_projection(|| GuideStages::load(package))
            .challenges
            .get(zone)
            .is_some_and(|ids| ids.iter().any(|id| stage_cleared(state, id)))
}

pub(super) const VOUCHER_STORES: [&str; 4] = ["LS", "HS", "CLASSIC", "ES"];

fn exchange_done(state: &mut PlayerState) -> bool {
    VOUCHER_STORES.iter().any(|store| {
        state
            .get(&["shop", store, "info"])
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|goods| {
                goods
                    .iter()
                    .any(|good| good.field_i64("count").is_some_and(|count| count > 0))
            })
    })
}

fn building_done(state: &mut PlayerState, description: &str) -> bool {
    if let Some(level) = number_after(description, "中枢升级至LV.") {
        return state.object_rows(&["building", "roomSlots"]).is_some_and(|mut rooms| {
            rooms.any(|(_, room)| {
                room.get_str("roomId").as_deref() == Some("CONTROL")
                    && room.get_i64("level").is_some_and(|value| value >= level)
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
                        && instance.field_array("rewardStatus").is_some_and(|claimed| {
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
        1 => {
            if let Some(code) = description
                .strip_prefix("通关主题曲")
                .or_else(|| description.strip_prefix("继续推进主题曲，通关"))
            {
                package
                    .record(STAGE_TABLE, STAGES_CONTAINER, place)
                    .is_some_and(|stage| {
                        super::battle::stage_type(stage) == Some("MAIN")
                            && stage.nonempty_str("Code") == Some(code)
                    })
                    && stage_cleared(state, place)
            } else {
                challenge_done(state, package, place, description)
            }
        }
        2 => character_done(state, package, description),
        3 => resource_done(state, package, description),
        4 => place == "LQCSHOP" && exchange_done(state),
        5 => building_done(state, description),
        6 => annihilation_done(state, package, place, description),
        _ => false,
    }
}

pub(super) fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<usize> {
    let data = some_or!(v3::available_data(state, package, now), return Ok(0));
    let migrated = usize::from(v3::migrate_completed_guide(state, package)?);
    Ok(migrated + project_initial_guide(state, package, data)?)
}

pub(crate) fn project_initial_guide(
    state: &mut PlayerState,
    package: &Package,
    data: Record<'_>,
) -> RuleResult<usize> {
    let guide = package.cached_projection(|| GuideData::load(data));
    let guide = guide.as_ref().as_ref().map_err(Clone::clone)?;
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
            if let Some(value) = row.as_ref().and_then(|row| binary_progress(row, phase)) {
                if value == 0 && group_open && completed(state, package, mission) {
                    state.set_value(&path, &nodes[1])?;
                    touched += 1;
                }
                continue;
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
                state.set_value(&path, next)?;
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
) -> RuleResult {
    let Some(data) = v3::available_data(state, package, now) else {
        return Ok(());
    };
    let Some(definition) = v3::lookup(data, "MissionData", id) else {
        return Ok(());
    };
    refresh(state, package, now)?;
    let node = some_or!(
        state.get(&["mission", "missions", BUCKET, id]),
        return Ok(())
    );
    if node.field_i64("state") != Some(MISSION_STATE_ACTIVE)
        || node.pointer("/progress/0/value").and_then(Value::as_i64) != Some(1)
    {
        return Ok(());
    }
    let rewards = definition
        .list("Rewards")
        .map(|list| RewardBundle::from_list(package, list)).transpose()?
        .filter(|rewards| !rewards.is_empty())
        .or_internal("见习任务奖励配置缺失")?;
    let mut prepared = state.fork();
    v3::refresh_daily(&mut prepared, package, now)?;
    let point_id = v3::milestone_point_id(&mut prepared, data)?;
    let (points, rewards): (Vec<_>, Vec<_>) = rewards
        .into_iter()
        .partition(|reward| reward.id == point_id);
    RuleError::internal_if(
        points.iter().any(|reward| reward.item_type != POINT_TYPE)
            || rewards.iter().any(|reward| reward.item_type == POINT_TYPE),
        "见习任务积分奖励与里程碑配置不符",
    )?;
    if !points.is_empty() {
        let previous = prepared.get_i64(v3::MILESTONE_POINTS).unwrap_or(0);
        let new_total = points.iter().fold(previous, |total, reward| {
            total.saturating_add(reward.count.max(0))
        });
        prepared.set_i64(v3::MILESTONE_POINTS, new_total)?;
    }
    let granted = if rewards.is_empty() {
        GrantOutcome::default()
    } else {
        v3::grant(&mut prepared, package, now, rewards)?
    };
    write_mission_node(&mut prepared, BUCKET, id, MISSION_STATE_CLAIMED, 1, 1)?;
    prepared.record_rule("领取已完成的见习任务奖励");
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
