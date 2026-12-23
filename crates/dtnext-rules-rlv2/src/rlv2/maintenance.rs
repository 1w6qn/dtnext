use super::{map, outer};
use dtnext_data::record::key_values;
use dtnext_rules_core::{character::official_skills, ext::*, prelude::*};
use std::collections::BTreeMap;

pub fn rogue_2_progress_value(s: &mut PlayerState, key: &str) -> i64 {
    ext_get_i64(s, &["rlv2", "progress", "rogue_2", "stats", key]).unwrap_or_default()
}
pub fn rogue_4_run_count(s: &mut PlayerState, key: &str) -> i64 {
    if key == "passedZone3" {
        return ext_get_i64(s, &["rlv2", "run", "facts", "zones", "zone_3"]).unwrap_or_default();
    }
    ext_get_i64(s, &["rlv2", "run", key])
        .or_else(|| ext_get_i64(s, &["rlv2", "run", "record", key]))
        .unwrap_or_default()
}
pub fn rogue_2_band_unlocked(id: &str) -> bool {
    id.strip_prefix("rogue_2_band_")
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|n| matches!(n, 1..=11 | 15 | 19))
}
pub fn rogue_2_best_normal_grade(entry: &Value) -> Option<i64> {
    entry["record"]["bandGrade"]
        .object_values()
        .flat_map(|band| band.object_values())
        .filter_map(Value::as_i64)
        .max()
}
pub fn rogue_4_best_normal_grade(s: &mut PlayerState, entry: &Value) -> Option<i64> {
    ext_get(s, &["rlv2", "progress", "rogue_4", "endings", "NORMAL"])
        .unwrap_or_default()
        .object_values()
        .filter_map(Value::as_i64)
        .max()
        .max(rogue_2_best_normal_grade(entry))
}

pub struct EndingClear {
    pub grade: i64,
}
pub fn rogue_6_ending_clears(
    s: &mut PlayerState,
    entry: &Value,
    mode: &str,
) -> BTreeMap<String, EndingClear> {
    let mut out = BTreeMap::new();
    for (ending, _) in entry["record"]["endingCnt"][mode]
        .object_entries()
        .filter(|(_, v)| v.i64_or_zero() > 0)
    {
        let grade = if mode == "NORMAL" {
            entry["record"]["bandGrade"]
                .object_values()
                .filter_map(|v| v.field_i64(ending))
                .max()
        } else {
            None
        };
        out.insert(
            ending.clone(),
            EndingClear {
                grade: grade.unwrap_or_default(),
            },
        );
    }
    let grades = ext_get(s, &["rlv2", "progress", "rogue_6", "endings", mode]).unwrap_or_default();
    for (ending, grade) in grades.object_entries() {
        let clear = out
            .entry(ending.clone())
            .or_insert(EndingClear { grade: 0 });
        clear.grade = clear.grade.max(grade.i64_or_zero());
    }
    out
}

pub fn repair_ending_progress(p: &Package, t: &str, entry: &mut Value) {
    let Some(book) = outer::detail(p, t)
        .ok()
        .and_then(|r| r.table("ArchiveComp"))
        .and_then(|r| r.table("Endbook"))
    else {
        return;
    };
    for (_, row) in key_values(book.list("Endbook")) {
        let Some(id) = row.nonempty_str("EndingId") else {
            continue;
        };
        let count = entry["record"]["endingCnt"]["NORMAL"][id].i64_or_zero();
        if count == 0 {
            continue;
        }
        if let Some(cg) = row.nonempty_str("CgId") {
            if entry["collect"]["pic"][cg].is_null() {
                entry["collect"]["pic"][cg] = json!(1);
            }
        }
        for item in row.records("ClientEndbookItemDatas") {
            let Some(key) = item.nonempty_str("EndBookId") else {
                continue;
            };
            let desc = item.str("UnlockDesc").unwrap_or_default();
            let target = desc
                .strip_prefix("见证")
                .and_then(|v| v.split_once('次'))
                .and_then(|(v, _)| v.parse::<i64>().ok());
            let Some(target) = target else { continue };
            if entry["collect"]["endbook"][key]["state"] == 1 {
                continue;
            }
            entry["collect"]["endbook"][key] =
                json!({"state":i64::from(count>=target),"progress":[count.min(target),target]});
        }
    }
}
pub fn reveal_walkable_from_cursor(_s: &mut PlayerState, current: &mut Value, cursor: &Value) {
    map::reveal_grid(current, cursor);
}
pub fn repair_recruit_skills(_s: &mut PlayerState, p: &Package, current: &mut Value) {
    if current["record"]["brief"].is_object() {
        return;
    }
    let restore = |unit: &mut Value| {
        let Some(id) = unit.field_str("charId") else {
            return;
        };
        if unit["skills"].array_items().len() > 0 || unit["currentTmpl"].is_string() {
            return;
        }
        let phase = unit["evolvePhase"].i64_or_zero();
        let skills:Vec<_>=official_skills(p,id).into_iter().map(|(id,required)|json!({"skillId":id,"unlock":i64::from(phase>=required),"state":0,"specializeLevel":0,"completeUpgradeTime":-1})).collect();
        if !skills.is_empty() {
            unit["skills"] = Value::Array(skills);
        }
    };
    if let Some(chars) = current
        .pointer_mut("/troop/chars")
        .and_then(Value::as_object_mut)
    {
        for unit in chars.values_mut() {
            restore(unit)
        }
    }
    if let Some(tickets) = current
        .pointer_mut("/inventory/recruit")
        .and_then(Value::as_object_mut)
    {
        for ticket in tickets.values_mut() {
            if let Some(choices) = ticket.get_mut("list").and_then(Value::as_array_mut) {
                for unit in choices {
                    restore(unit)
                }
            }
        }
    }
}
pub fn repair_empty_stashed_ticket_choices(p: &Package, current: &mut Value) {
    if current["record"]["brief"].is_object() {
        return;
    }
    let Some(t) = current["game"].field_str("theme") else {
        return;
    };
    let Ok(d) = outer::detail(p, t) else { return };
    let Some(stash) = current
        .pointer_mut("/inventory/stashRecruit")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for item in stash {
        if item.as_str().is_some_and(|v| !v.is_empty()) {
            continue;
        }
        if let Some(id) = item
            .field_str("id")
            .and_then(|v| d.dict_record("StashableTickets", v))
            .and_then(|row| row.nonempty_str("StashedTicketId"))
        {
            *item = json!(id);
        }
    }
}
pub fn repair_pending_reward_tickets(
    s: &mut PlayerState,
    _p: &Package,
    current: &mut Value,
) -> RuleResult<Option<Value>> {
    if current["record"]["brief"].is_object()
        || !current["player"]["pending"]
            .array_items()
            .any(|e| e["type"] == "BATTLE_REWARD")
    {
        return Ok(None);
    }
    let mut ids = vec![];
    for (index, ticket) in current["inventory"]["recruit"].object_entries() {
        if ticket["state"] == 1
            && ticket["list"].array_items().len() > 0
            && !current["player"]["pending"]
                .array_items()
                .any(|e| e["content"]["recruit"]["ticket"] == index.as_str())
            && s.contains(&[EXT, "rlv2", "run", "offers", index])
        {
            ids.push(index.clone());
        }
    }
    if ids.is_empty() {
        return Ok(None);
    }
    let mut private = s.get(&[EXT]).or_internal("招募来源缺失")?;
    let mut seq = private["rlv2"]["run"]["nextEvent"]
        .as_i64()
        .or_internal("缺少事件序号")?;
    let events = current["player"]["pending"]
        .as_array_mut()
        .or_internal("招募事件序列缺失")?;
    for (i, id) in ids.iter().enumerate() {
        events.insert(i,json!({"type":"RECRUIT","index":format!("e_{seq}"),"content":{"recruit":{"ticket":id}}}));
        seq += 1;
    }
    private["rlv2"]["run"]["nextEvent"] = json!(seq);
    Ok(Some(private))
}
pub fn repair_duel_node(current: &mut Value, snapshot: Option<&Value>) -> bool {
    let Some(duel) = snapshot.filter(|v| v["source"] == "duel") else {
        return false;
    };
    let Some(event) = duel.field_str("event") else {
        return false;
    };
    if current["player"]["pending"]
        .array_items()
        .any(|v| v["index"] == event && v["type"] == "BATTLE")
    {
        return false;
    }
    if let (Some(z), Some(key), Some(stage)) = (
        duel["visit"].field_str("zone"),
        duel["visit"].field_str("node"),
        duel.field_str("stage"),
    ) {
        if let Some(node) = current
            .pointer_mut(&format!("/map/zones/{z}/nodes/{key}"))
            .and_then(Value::as_object_mut)
        {
            if node.get("stage").and_then(Value::as_str) == Some(stage) {
                node.remove("stage");
            }
        }
    }
    true
}
