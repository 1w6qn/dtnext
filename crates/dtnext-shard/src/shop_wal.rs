//! 商店 WAL 的结果收据：重放已发生的状态变化，不再查询当时的商品表。
//!
//! 因而商品退市、内容包更新或业务时间推进后，仍能恢复原来的扣费、发奖和
//! 商店计数（包括隐藏分区 `dnExt`）。无版本的历史日志由调用方保留原重放分支。

use anyhow::{bail, ensure, Context, Result};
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

enum Operation<'a> {
    Set {
        path: Vec<&'a str>,
        value: &'a Value,
    },
    Remove {
        path: Vec<&'a str>,
    },
}

/// 先校验整张收据，再原子应用；不依赖内容包、商品表或业务时间。
pub(super) fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
    let receipt = payload
        .as_object()
        .context("shop WAL receipt must be an object")?;
    ensure!(
        receipt.get("shopVersion").and_then(Value::as_u64) == Some(2),
        "unsupported or invalid shop WAL receipt version"
    );
    let ops = receipt
        .get("ops")
        .and_then(Value::as_array)
        .context("shop WAL receipt ops must be an array")?;
    let operations: Vec<Operation<'_>> = ops
        .iter()
        .enumerate()
        .map(|(index, operation)| {
            validate_operation(operation)
                .with_context(|| format!("invalid shop WAL operation {index}"))
        })
        .collect::<Result<_>>()?;

    let mut prepared = state.fork();
    for (index, operation) in operations.into_iter().enumerate() {
        match operation {
            Operation::Set { path, value } => {
                prepared
                    .set_value(&path, value.clone())
                    .with_context(|| format!("cannot apply shop WAL set operation {index}"))?;
            }
            Operation::Remove { path } => {
                ensure!(
                    prepared
                        .remove_value_with_delta(&path)
                        .with_context(|| format!(
                            "cannot apply shop WAL remove operation {index}"
                        ))?,
                    "shop WAL remove operation {index} targets a missing path {path:?}"
                );
            }
        }
    }
    *state = prepared;
    Ok(())
}

fn validate_operation(operation: &Value) -> Result<Operation<'_>> {
    let operation = operation
        .as_object()
        .context("operation must be an object")?;
    let kind = operation
        .get("op")
        .and_then(Value::as_str)
        .context("operation op must be a string")?;
    let path: Vec<&str> = operation
        .get("path")
        .and_then(Value::as_array)
        .context("operation path must be an array")?
        .iter()
        .map(|segment| segment.as_str().context("path segment must be a string"))
        .collect::<Result<_>>()?;
    ensure!(
        path.first().is_some_and(|root| !root.is_empty()),
        "operation path must start with a nonempty partition name"
    );
    // 分区以下的空键是合法存档字段；未知字段也原样保留，不在此绑定业务白名单。
    match kind {
        "set" => {
            ensure!(
                operation.len() == 3,
                "set operation must contain only op, path and value"
            );
            let value = operation
                .get("value")
                .context("set operation has no value")?;
            ensure!(
                path.len() > 1 || value.is_object(),
                "a whole state partition must be an object"
            );
            Ok(Operation::Set { path, value })
        }
        "remove" => {
            ensure!(
                operation.len() == 2,
                "remove operation must contain only op and path"
            );
            ensure!(
                path.len() > 1,
                "removing a whole state partition is unsupported"
            );
            Ok(Operation::Remove { path })
        }
        _ => bail!("unsupported shop WAL operation {kind:?}"),
    }
}
