use dtnext_data::Package;
use serde_json::{json, Value};

use super::{RLV2_DETAILS, RLV2_TABLE};

// 2.7.91 内容包用 UnlockDesc 描述黑流树海和水月的三次见证条件。
const WITNESS_GOAL: i64 = 3;

pub(super) fn repeated_ending_progress(count: i64) -> Value {
    if count >= WITNESS_GOAL {
        json!({"state": 1, "progress": null})
    } else {
        json!({"state": 0, "progress": [count, WITNESS_GOAL]})
    }
}

pub(crate) fn repair_ending_progress(pkg: &Package, theme: &str, outer: &mut Value) {
    let sort_order = match theme {
        "rogue_2" => 2,
        "rogue_6" => 3,
        _ => return,
    };
    let Some(entries) = outer.pointer_mut("/collect/endBook").and_then(Value::as_object_mut) else {
        return;
    };
    if entries.is_empty() {
        return;
    }
    let Some(books) = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, theme)
        .and_then(|detail| detail.table("ArchiveComp"))
        .and_then(|archive| archive.table("Endbook"))
        .and_then(|archive| archive.list("Endbook"))
    else {
        return;
    };
    for book in (0..books.len()).filter_map(|i| books.table(i)?.table("Value")) {
        let Some(items) = book.list("ClientEndbookItemDatas") else {
            continue;
        };
        for item in (0..items.len()).filter_map(|i| items.table(i)) {
            if item.i64("SortId") != Some(sort_order) {
                continue;
            }
            let Some(entry) = item.str("EndBookId").and_then(|id| entries.get_mut(id)) else {
                continue;
            };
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
