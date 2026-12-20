//! 定时线索的倾向。技能作用域和触发取内容包；权重换算是本服策略，不是官服概率表。

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::{roll, ClueConstants, CLUE_BASE_SECONDS, CLUE_ROOT_CLASS, CLUE_TABLE};
use crate::building_skills::{active_buffs_with_slot_selection, ActiveBuff};
use crate::ext::{ext_get_i64, ext_get_str, ext_read, ext_remove, ext_set, ext_set_i64, ext_write};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const ENABLED: &[&str] = &["clue", "tendencySince"];
const RUNS: &[&str] = &["clue", "tendencyRuns"];
const SCOPE: &[&str] = &["clue", "tendencyScopeSince"];
// 2024 年抓包只观察到附加权重 0.3；普通派系倾向的时间暖机和未命中累积
// 仍沿用本仓已有口径。
const STEP: f64 = 0.30;
const MAX_STACKS: i64 = 10;

#[derive(Clone, Copy)]
enum TendencyEffect {
    NamedFaction { misses: bool },
    CoworkerFactions,
    Board { owned: bool, during_share: bool },
    UnownedBoardWithPartner(&'static str),
    ControlMeetingAffinity,
    ControlFaction,
    HireContacts,
}

struct TendencySkillRule {
    room: &'static str,
    family: &'static str,
    tracks_run: bool,
    effect: TendencyEffect,
}

const SKILL_RULES: &[TendencySkillRule] = &[
    TendencySkillRule {
        room: "MEETING",
        family: "meet_team",
        tracks_run: true,
        effect: TendencyEffect::NamedFaction { misses: false },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd&team",
        tracks_run: true,
        effect: TendencyEffect::NamedFaction { misses: false },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_flag",
        tracks_run: true,
        effect: TendencyEffect::NamedFaction { misses: true },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_team&char",
        tracks_run: false,
        effect: TendencyEffect::CoworkerFactions,
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd_Owned",
        tracks_run: false,
        effect: TendencyEffect::Board {
            owned: true,
            during_share: false,
        },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd_notOwned&exchange",
        tracks_run: false,
        effect: TendencyEffect::Board {
            owned: false,
            during_share: true,
        },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd_notOwned",
        tracks_run: false,
        effect: TendencyEffect::Board {
            owned: false,
            during_share: false,
        },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd_notOwned_P",
        tracks_run: false,
        effect: TendencyEffect::Board {
            owned: false,
            during_share: false,
        },
    },
    TendencySkillRule {
        room: "MEETING",
        family: "meet_spd&bd",
        tracks_run: false,
        effect: TendencyEffect::UnownedBoardWithPartner("虎狼丸"),
    },
    TendencySkillRule {
        room: "CONTROL",
        family: "control_clue_cost&faction",
        tracks_run: false,
        effect: TendencyEffect::Board {
            owned: false,
            during_share: false,
        },
    },
    TendencySkillRule {
        room: "CONTROL",
        family: "control_clue_cost",
        tracks_run: false,
        effect: TendencyEffect::ControlMeetingAffinity,
    },
    TendencySkillRule {
        room: "CONTROL",
        family: "control_clue_faction",
        tracks_run: true,
        effect: TendencyEffect::ControlFaction,
    },
    TendencySkillRule {
        room: "HIRE",
        family: "hire_spd&clue2",
        tracks_run: true,
        effect: TendencyEffect::HireContacts,
    },
];

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Run {
    since: i64,
    misses: BTreeMap<String, i64>,
    contacts: i64,
}

type Runs = BTreeMap<String, Run>;

pub fn enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ENABLED).is_some()
}

pub fn enable(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, ENABLED, now)?;
    Ok(())
}

pub fn scope_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, SCOPE).is_some()
}

pub fn enable_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, SCOPE, now)?;
    Ok(())
}

fn read_runs(state: &mut PlayerState) -> Result<Runs, RuleError> {
    Ok(ext_read(state, RUNS)?.unwrap_or_default())
}

fn write_runs(state: &mut PlayerState, runs: &Runs) -> Result<(), RuleError> {
    if runs.is_empty() {
        ext_remove(state, RUNS)?;
    } else {
        ext_write(state, RUNS, runs)?;
    }
    Ok(())
}

fn run_key(slot: &str, seat: usize, inst: i64, buff: &ActiveBuff) -> String {
    format!("{slot}:{seat}:{inst}:{}", buff.buff_id)
}

fn uses_run(room: &str, buff: &ActiveBuff) -> bool {
    tendency_skill_rule(room, buff).is_some_and(|rule| rule.tracks_run)
}

fn tendency_skill_rule(room: &str, buff: &ActiveBuff) -> Option<&'static TendencySkillRule> {
    let family = buff.family().as_str();
    SKILL_RULES
        .iter()
        .find(|rule| rule.room == room && rule.family == family)
}

fn seats(state: &mut PlayerState, slot: &str) -> Vec<(usize, i64)> {
    state
        .get(&["building", "roomSlots", slot, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .filter_map(|(seat, member)| Some((seat, member.as_i64().filter(|id| *id > 0)?)))
        .collect()
}

pub(crate) fn reconcile(
    state: &mut PlayerState,
    rooms: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    now: i64,
) -> Result<(), RuleError> {
    let Some(since) = ext_get_i64(state, ENABLED).filter(|since| *since <= now) else {
        return Ok(());
    };
    let mut existing = read_runs(state)?;
    let mut current = Runs::new();
    for (slot, room, _, members) in rooms {
        if !matches!(room.as_str(), "CONTROL" | "HIRE" | "MEETING") || members.is_empty() {
            continue;
        }
        for (seat, inst) in seats(state, slot) {
            for buff in active
                .get(&inst)
                .into_iter()
                .flatten()
                .filter(|buff| uses_run(room, buff))
            {
                let key = run_key(slot, seat, inst, buff);
                let run = existing.remove(&key).unwrap_or_else(|| Run {
                    since: now.max(since),
                    ..Run::default()
                });
                current.insert(key, run);
            }
        }
    }
    write_runs(state, &current)
}

struct Worker {
    slot: String,
    seat: usize,
    inst: i64,
    char_id: String,
    buffs: Vec<ActiveBuff>,
}

fn workers(state: &mut PlayerState, package: &Package, room: &str, slot: &str) -> Vec<Worker> {
    seats(state, slot)
        .into_iter()
        .filter_map(|(seat, inst)| {
            let key = inst.to_string();
            if state
                .get_f64(&["building", "chars", &key, "ap"])
                .unwrap_or(1.0)
                <= 0.0
            {
                return None;
            }
            let char_id = state.get_str(&["troop", "chars", &key, "charId"])?;
            let level = state
                .get_i64(&["troop", "chars", &key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            let buffs = active_buffs_with_slot_selection(
                package, &char_id, level, phase, room, false, true,
            );
            Some(Worker {
                slot: slot.to_owned(),
                seat,
                inst,
                char_id,
                buffs,
            })
        })
        .collect()
}

fn all_workers(state: &mut PlayerState, package: &Package, room: &str) -> Vec<Worker> {
    let mut slots = state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default();
    slots.sort_unstable();
    let mut out = Vec::new();
    for slot in slots {
        if state
            .get_str(&["building", "roomSlots", &slot, "roomId"])
            .as_deref()
            == Some(room)
        {
            out.extend(workers(state, package, room, &slot));
        }
    }
    out
}

fn contact_runs(state: &mut PlayerState, slot: &str) -> Result<Option<Runs>, RuleError> {
    if !enabled(state) {
        return Ok(None);
    }
    let runs = read_runs(state)?;
    let records = runs.keys().any(|key| {
        key.split_once(':').is_some_and(|(id, _)| id == slot)
            && key.contains(":hire_spd&clue2[")
    });
    Ok(records.then_some(runs))
}

pub(crate) fn records_contacts(state: &mut PlayerState, slot: &str) -> Result<bool, RuleError> {
    Ok(contact_runs(state, slot)?.is_some())
}

pub(crate) fn record_contacts(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    gained: i64,
) -> Result<(), RuleError> {
    let Some(mut runs) = contact_runs(state, slot)? else {
        return Ok(());
    };
    for worker in workers(state, package, "HIRE", slot) {
        for buff in worker.buffs.iter().filter(|buff| uses_run("HIRE", buff)) {
            if let Some(run) = runs.get_mut(&run_key(slot, worker.seat, worker.inst, buff)) {
                run.contacts = run.contacts.saturating_add(gained).min(MAX_STACKS);
            }
        }
    }
    write_runs(state, &runs)
}

fn named_faction<'a>(package: &'a Package, desc: &str) -> Option<&'a str> {
    let clues = package
        .root_record(CLUE_TABLE, CLUE_ROOT_CLASS)?
        .list("Clues")?;
    (0..clues.len())
        .filter_map(|index| {
            let row = clues.table(index)?;
            let name = row.str("ClueName").filter(|name| !name.is_empty())?;
            desc.contains(name)
                .then_some((name.len(), row.str("ClueType")?))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, faction)| faction)
}

fn own_faction(package: &Package, constants: &ClueConstants, id: &str) -> Option<usize> {
    let row = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
    ["GroupId", "TeamId", "NationId"]
        .into_iter()
        .find_map(|field| {
            let faction = row.str(field)?;
            let faction = if faction.eq_ignore_ascii_case("karlan") {
                "KJERAG"
            } else {
                faction
            };
            constants
                .factions
                .iter()
                .position(|code| code.eq_ignore_ascii_case(faction))
        })
}

fn warmup(run: Option<&Run>, now: i64) -> f64 {
    let elapsed = run
        .map_or(0, |run| now.saturating_sub(run.since))
        .clamp(0, CLUE_BASE_SECONDS);
    1.0 + elapsed as f64 / CLUE_BASE_SECONDS as f64
}

fn choose(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    slot: &str,
    room: &Value,
    (now, calendar): (i64, i64),
    (seed_time, salt): (i64, u64),
    guaranteed: Option<&str>,
) -> Result<String, RuleError> {
    let meeting = workers(state, package, "MEETING", slot);
    let control = all_workers(state, package, "CONTROL");
    let offices = all_workers(state, package, "HIRE");
    let revised_scope = scope_enabled(state);
    let mut runs = read_runs(state)?;
    let in_share = room["infoShare"]["ts"]
        .as_i64()
        .is_some_and(|end| end > calendar);
    let mut weights = vec![1.0; constants.factions.len()];
    let mut meeting_tendencies = Vec::new();
    let mut misses = Vec::new();
    for worker in &meeting {
        for buff in &worker.buffs {
            let Some(rule) = tendency_skill_rule("MEETING", buff) else {
                continue;
            };
            match rule.effect {
                TendencyEffect::NamedFaction { misses: track_misses } => {
                    let Some(index) = named_faction(package, &buff.description)
                        .and_then(|kind| constants.factions.iter().position(|item| item == kind))
                    else {
                        continue;
                    };
                    let expected = constants.factions[index].as_str();
                    let key = run_key(&worker.slot, worker.seat, worker.inst, buff);
                    let run = runs.get(&key);
                    let contribution = if track_misses {
                        let count = run
                            .and_then(|run| run.misses.get(expected))
                            .copied()
                            .unwrap_or(0);
                        misses.push((key, expected));
                        STEP * warmup(run, now) * count as f64
                    } else {
                        STEP * warmup(run, now)
                    };
                    weights[index] += contribution;
                    if contribution > 0.0 || !track_misses {
                        meeting_tendencies.push((index, contribution));
                    }
                }
                TendencyEffect::CoworkerFactions => {
                    for other in meeting.iter().filter(|other| other.inst != worker.inst) {
                        if let Some(index) = own_faction(package, constants, &other.char_id) {
                            weights[index] += STEP;
                            meeting_tendencies.push((index, STEP));
                        }
                    }
                }
                TendencyEffect::Board {
                    owned,
                    during_share,
                } if !during_share || in_share => {
                    board_weights(constants, room, &mut weights, owned);
                }
                TendencyEffect::UnownedBoardWithPartner(partner_name)
                    if buff.description.contains("尚未拥有的线索") =>
                {
                    let paired = buff.buff_id != "meet_spd&bd[999]"
                        || meeting.iter().any(|other| {
                            other.inst != worker.inst
                                && crate::skill_text::character_name(package, &other.char_id)
                                    == Some(partner_name)
                        });
                    if paired {
                        board_weights(constants, room, &mut weights, false);
                    }
                }
                _ => {}
            }
        }
    }
    let mut control_meeting_boost = 0.0;
    for worker in &control {
        for buff in &worker.buffs {
            let Some(rule) = tendency_skill_rule("CONTROL", buff) else {
                continue;
            };
            match rule.effect {
                TendencyEffect::Board { owned, .. } => {
                    board_weights(constants, room, &mut weights, owned);
                }
                TendencyEffect::ControlMeetingAffinity => {
                    if revised_scope {
                        control_meeting_boost += if buff.description.contains("小幅提升") {
                            0.5
                        } else {
                            1.0
                        };
                    } else {
                        let step = if buff.description.contains("小幅提升") {
                            STEP / 2.0
                        } else {
                            STEP
                        };
                        for worker in &meeting {
                            if let Some(index) = own_faction(package, constants, &worker.char_id) {
                                weights[index] += step;
                            }
                        }
                    }
                }
                TendencyEffect::ControlFaction => {
                    if let Some(index) =
                        named_faction(package, &buff.description).and_then(|kind| {
                            constants
                                .factions
                                .iter()
                                .position(|faction| faction == kind)
                        })
                    {
                        let run = runs.get(&run_key(&worker.slot, worker.seat, worker.inst, buff));
                        weights[index] += STEP * warmup(run, now);
                    }
                }
                _ => {}
            }
        }
    }
    if revised_scope && control_meeting_boost > 0.0 {
        for (index, contribution) in meeting_tendencies {
            weights[index] += contribution * control_meeting_boost;
        }
    }
    let recruit_slots = crate::resource_points::extra_recruit_slots_from_state(state).clamp(0, 3);
    for worker in &offices {
        for buff in &worker.buffs {
            if !matches!(
                tendency_skill_rule("HIRE", buff).map(|rule| rule.effect),
                Some(TendencyEffect::HireContacts)
            ) {
                continue;
            }
            if let Some(index) = named_faction(package, &buff.description).and_then(|kind| {
                constants
                    .factions
                    .iter()
                    .position(|faction| faction == kind)
            }) {
                let run = runs.get(&run_key(&worker.slot, worker.seat, worker.inst, buff));
                let contacts = run.map_or(0, |run| run.contacts);
                weights[index] +=
                    STEP * warmup(run, now) * contacts as f64 * (1 + recruit_slots) as f64 / 4.0;
            }
        }
    }
    let faction = guaranteed.map(str::to_owned).unwrap_or_else(|| {
        let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
        let mut ticket = roll(&uid, seed_time, salt) * weights.iter().sum::<f64>();
        for (weight, faction) in weights.iter().zip(&constants.factions) {
            if ticket < *weight {
                return faction.clone();
            }
            ticket -= *weight;
        }
        constants
            .factions
            .last()
            .cloned()
            .unwrap_or_else(|| "RHINE".to_owned())
    });
    for (key, expected) in &misses {
        if let Some(run) = runs.get_mut(key) {
            if faction == *expected {
                run.misses.remove(*expected);
            } else {
                let count = run.misses.entry((*expected).to_owned()).or_default();
                *count = count.saturating_add(1).min(MAX_STACKS);
            }
        }
    }
    if !misses.is_empty() {
        write_runs(state, &runs)?;
    }
    Ok(faction)
}

fn board_weights(constants: &ClueConstants, room: &Value, weights: &mut [f64], owned: bool) {
    for (weight, faction) in weights.iter_mut().zip(&constants.factions) {
        let present = room["board"]
            .get(faction)
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty());
        if present == owned {
            *weight += STEP;
        }
    }
}

/// 完成时决定派系和未命中计数；满库只冻结一次，腾位不重抽。
pub(super) fn complete(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    slot: &str,
    room: &Value,
    (now, calendar): (i64, i64),
    (seed_time, salt): (i64, u64),
    guaranteed: Option<&str>,
    (held, full): (bool, bool),
) -> Result<Option<String>, RuleError> {
    let key = ["clue", "heldFaction", slot];
    if held {
        if let Some(faction) =
            ext_get_str(state, &key)
        {
            if full {
                return Ok(None);
            }
            ext_remove(state, &key)?;
            return Ok(Some(faction));
        }
        if full {
            // 启用前已完成的线索没有派系快照，不给当前工位补计未命中。
            return Ok(None);
        }
        let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
        return Ok(Some(guaranteed.map(str::to_owned).unwrap_or_else(|| {
            super::pick_faction(constants, &uid, seed_time, salt)
        })));
    }
    let faction = choose(
        state,
        package,
        constants,
        slot,
        room,
        (now, calendar),
        (seed_time, salt),
        guaranteed,
    )?;
    if full {
        ext_set(state, &key, json!(faction))?;
        Ok(None)
    } else {
        Ok(Some(faction))
    }
}
