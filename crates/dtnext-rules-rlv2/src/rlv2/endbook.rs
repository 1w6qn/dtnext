use dtnext_rules_core::some_or;
use crate::rlv2::content::RogueTables;
use dtnext_data::Package;
use serde_json::{json, Value};


// 2.7.91 内容包用 UnlockDesc 描述黑流树海和水月的三次见证条件。
const WITNESS_GOAL: i64 = 3;

pub(super) fn repeated_ending_progress(count: i64) -> Value {
    if count >= WITNESS_GOAL {
        json!({"state": 1, "progress": null})
    } else {
        json!({"state": 0, "progress": [count, WITNESS_GOAL]})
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
