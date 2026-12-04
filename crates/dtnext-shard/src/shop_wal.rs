//! 商店 WAL 的结果收据：重放已发生的状态变化，不再查询当时的商品表。
//!
//! 因而商品退市、内容包更新或业务时间推进后，仍能恢复原来的扣费、发奖和
//! 商店计数（包括隐藏分区 `dnExt`）。

use anyhow::{ensure, Context, Result};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

/// 只比较持久化脏分区；既不消费 dirty/delta，也不改变输入的惰性解析缓存。
pub(super) fn receipt(before: &mut PlayerState, after: &mut PlayerState) -> Result<Value> {
    let mut partitions: Vec<String> = after
        .persist_dirty_partitions()
        .into_iter()
        .map(str::to_owned)
        .collect();
    partitions.sort_unstable();

    let mut before = before.fork();
    let mut after = after.fork();
    let mut ops = Vec::new();
    for partition in partitions {
        ensure!(!partition.is_empty(), "shop WAL partition name is empty");
        let existed = before.partition_keys().any(|key| key == partition);
        let previous = before.get(&[partition.as_str()]);
        ensure!(
            !existed || previous.is_some(),
            "cannot read shop WAL before partition {partition:?}"
        );
        let current = after
            .get(&[partition.as_str()])
            .with_context(|| format!("cannot read shop WAL after partition {partition:?}"))?;
        diff(previous.as_ref(), &current, &mut vec![partition], &mut ops);
    }
    Ok(json!({"shopVersion": 2, "ops": ops}))
}

fn diff(before: Option<&Value>, after: &Value, path: &mut Vec<String>, ops: &mut Vec<Value>) {
    if before == Some(after) {
        return;
    }
    if let (Some(Value::Object(previous)), Value::Object(current)) = (before, after) {
        // serde_json::Map 的键有序；先删除，再递归写入，输出顺序不依赖哈希表。
        for key in previous.keys() {
            if !current.contains_key(key) {
                path.push(key.clone());
                ops.push(json!({"op": "remove", "path": &*path}));
                path.pop();
            }
        }
        for (key, value) in current {
            path.push(key.clone());
            diff(previous.get(key), value, path, ops);
            path.pop();
        }
    } else {
        // 新对象只记一次；数组和标量整体替换，不把下标误当对象字段。
        ops.push(json!({"op": "set", "path": &*path, "value": after}));
    }
}
