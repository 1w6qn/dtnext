use dtnext_rules_core::some_or;
use crate::rlv2::content::RogueTables;
use dtnext_data::{Package, Record, record::key_values};
use super::common::enrollment_open;
use serde_json::{json, Value};


// 2.7.91 内容包用 UnlockDesc 描述黑流树海和水月的三次见证条件。
const WITNESS_GOAL: i64 = 3;

pub(super) fn repeated_ending_progress(count: i64) -> Value {
    witness_progress(count, WITNESS_GOAL)
}

fn witness_progress(count: i64, goal: i64) -> Value {
    if count >= goal {
        json!({"state": 1, "progress": null})
    } else {
        json!({"state": 0, "progress": [count, goal]})
    }
}

/// The native archive table may supply an additional release boundary.
/// It never supplies the player's unlock condition.
pub(in crate::rlv2) fn released(
    pkg: &Package, detail: &Record<'_>, archive_type: &str, id: &str,
    local_enroll: Option<&str>, now: i64,
) -> bool {
    let authored = detail.table("ArchiveUnlockCond").and_then(|rows| rows.dict_record("Enroll", id))
        .filter(|row| row.i64("ArchiveType")
            .and_then(|value| pkg.enum_name("enum__Torappu_ActArchiveType", value)) == Some(archive_type))
        .and_then(|row| row.nonempty_str("EnrollId"));
    enrollment_open(detail, local_enroll, now) && enrollment_open(detail, authored, now)
}

fn witness_goal(detail: &Record<'_>, item: &Record<'_>, ending: &str) -> Option<i64> {
    let title = detail.dict_record("Endings", ending)?.nonempty_str("Name")?;
    let (digits, goal_title) = item.str("UnlockDesc")?.strip_prefix("见证")?.split_once("次“")?;
    if goal_title.strip_suffix('”')? != title || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok().filter(|n| *n > 0)
}

fn book<'p>(detail: &Record<'p>, ending: &str) -> Option<Record<'p>> {
    let archive = detail.table("ArchiveComp")?.table("Endbook")?;
    archive.records("Endbook").filter_map(|row| row.table("Value"))
        .find(|row| row.str("EndingId") == Some(ending))
}

fn project_pic(pkg: &Package, detail: &Record<'_>, book: &Record<'_>, outer: &mut Value, now: i64) {
    if let Some(cg) = book.nonempty_str("CgId").filter(|id| released(pkg, detail, "PIC", id, None, now)) {
        let slot = &mut outer["collect"]["pic"][cg];
        *slot = json!(slot.as_i64().unwrap_or(0).max(1));
    }
}

pub(in crate::rlv2) fn project_witnessed_clear(
    pkg: &Package, detail: &Record<'_>, outer: &mut Value, ending: &str, count: i64, now: i64,
) {
    let Some(book) = book(detail, ending) else { return; };
    project_pic(pkg, detail, &book, outer, now);
    for row in book.records("ClientEndbookItemDatas") {
        let Some(id) = row.nonempty_str("EndBookId") else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now) { continue; }
        let Some(goal) = witness_goal(detail, &row, ending) else { continue; };
        let slot = &mut outer["collect"]["endBook"][id];
        if slot["state"].as_i64().unwrap_or(0) < 1 {
            *slot = witness_progress(count.max(0), goal);
        }
    }
}

fn carried_relic(detail: &Record<'_>, current: &Value, display: &str) -> bool {
    let mut candidates = key_values(detail.list("Items"))
        .filter(|(id, item)| item.str("Name") == Some(display) && detail.dict_record("Relics", id).is_some());
    let Some((id, _)) = candidates.next() else { return false; };
    candidates.next().is_none() && super::has_relic(current, id)
}

/// Invoke after a real selected ending succeeds, not after merely seeing its
/// route. Unknown story pointers and unobserved battle conditions stay locked.
pub(in crate::rlv2) fn project_clear(
    pkg: &Package, detail: &Record<'_>, outer: &mut Value, current: &Value,
    ending: &str, now: i64,
) {
    let Some(book) = book(detail, ending) else { return; };
    project_pic(pkg, detail, &book, outer, now);
    let name = detail.dict_record("Endings", ending).and_then(|row| row.nonempty_str("Name"));
    for row in book.records("ClientEndbookItemDatas") {
        let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc"))
        else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
            || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
        { continue; }
        let with_relic = condition.strip_prefix("携带").and_then(|s| s.strip_suffix("通过结局"))
            .is_some_and(|display| !display.is_empty() && carried_relic(detail, current, display));
        // A clear proves the specifically named ending only for its own book.
        // It does not prove a same-run clear of a different ending.
        let named_own_ending = condition.strip_prefix("通过结局")
            .and_then(|s| s.strip_suffix("的情况下通过结局")).is_some_and(|s| Some(s) == name);
        if !with_relic && !named_own_ending { continue; }
        outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null});
    }
}

/// These positive conditions identify a unit in the original handbook and
/// require its actual REACH_EXIT in the battle that completed this ending.
pub(super) fn project_battle_conditions(
    state: &mut dtnext_rules_core::prelude::PlayerState, pkg: &Package, detail: &Record<'_>,
    outer: &mut Value, ending: &str, now: i64,
) {
    let Some(book) = book(detail, ending) else { return; };
    let battles = super::ending_details::observed_battles(state);
    for row in book.records("ClientEndbookItemDatas") {
        let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc")) else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
            || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
        { continue; }
        let Some(targets) = condition.strip_prefix("使<").and_then(|text| text.strip_suffix(">进入目标点并通过结局")) else { continue; };
        let wanted: Vec<_> = targets.split(">或<").collect();
        if wanted.is_empty() || wanted.iter().any(|name| name.is_empty() || name.contains(['<', '>'])) { continue; }
        let witnessed = battles.iter().any(|battle| {
            battle.victory && battle.ending.as_deref() == Some(ending)
                && battle.enemy_exits.iter().any(|(enemy, &count)| {
                    count > 0 && pkg.record("enemy_handbook_table", "EnemyData", enemy)
                        .and_then(|row| row.nonempty_str("Name")).is_some_and(|name| {
                            wanted.iter().any(|target| {
                                name == *target || name.split_once('，').is_some_and(|(base, _)| base == *target)
                            })
                        })
                })
        });
        if witnessed { outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null}); }
    }
}

pub fn repair_ending_progress(pkg: &Package, theme: &str, outer: &mut Value) {
    let sort_order = match theme {
        "rogue_2" => 2,
        "rogue_6" => 3,
        _ => return,
    };
    let entries = some_or!(outer.pointer_mut("/collect/endBook").and_then(Value::as_object_mut), return);
    if entries.is_empty() {
        return;
    }
    let Some(books) = pkg.rogue_detail(theme)
        .and_then(|detail| detail.table("ArchiveComp"))
        .and_then(|archive| archive.table("Endbook"))
        .and_then(|archive| archive.list("Endbook"))
    else {
        return;
    };
    for book in (0..books.len()).filter_map(|i| books.table(i)?.table("Value")) {
        let items = some_or!(book.list("ClientEndbookItemDatas"), continue);
        for item in items.records() {
            if item.i64("SortId") != Some(sort_order) {
                continue;
            }
            let entry = some_or!(item.str("EndBookId").and_then(|id| entries.get_mut(id)), continue);
            if entry["state"].as_i64() != Some(0) {
                continue;
            }
            // PC 2.7.91 的 EndbookModel 无条件读取未解锁条目的 progress[0] 和 progress[1]。
            if let Some(progress) = entry.get_mut("progress").and_then(Value::as_array_mut) {
                if matches!(progress.as_slice(), [count] if count.is_i64()) {
                    progress.push(json!(WITNESS_GOAL));
                }
            }
        }
    }
}
