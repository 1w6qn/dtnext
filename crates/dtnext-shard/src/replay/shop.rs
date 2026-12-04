//! 商店结算收据。危机合约记录将同一份收据放在 receipt 字段。

use super::{record_payload, PendingFormat};
use crate::persist::*;
use anyhow::{bail, ensure, Context, Result};
use dtnext_state::PlayerState;
use dtnext_store::wal::Record;
use serde_json::Value;

pub(super) enum Receipt {
    Shop,
    Crisis,
}

impl Receipt {
    pub(super) fn for_op(op: u16) -> Option<Self> {
        if (OP_SHOP_BUY_LOW_GOOD..=OP_SHOP_USE_VOUCHER_SKIN).contains(&op)
            || matches!(
                op,
                OP_SHOP_REFRESH_MONTHLY | OP_SHOP_REFRESH_GP | OP_TEMPLATE_SHOP_BUY
            )
        {
            Some(Self::Shop)
        } else if (OP_CRISIS_GET_INFO..=OP_CRISIS_V2_CONFIRM_MISSIONS).contains(&op)
            && !matches!(op, 170 | 178)
        {
            Some(Self::Crisis)
        } else {
            None
        }
    }

    pub(super) fn pending_format(self) -> PendingFormat {
        match self {
            Self::Shop => PendingFormat::JsonVersion("shopVersion", 2),
            Self::Crisis => PendingFormat::JsonVersion("crisisVersion", 1),
        }
    }

    pub(super) fn apply(self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        match self {
            Self::Shop => {
                if let Err(error) = replay(state, &payload) {
                    tracing::error!(seq = record.seq, %error, "shop receipt replay failed; state unchanged");
                }
            }
            Self::Crisis => {
                let result = payload
                    .get("receipt")
                    .context("missing crisis receipt")
                    .and_then(|receipt| replay(state, receipt));
                if let Err(error) = result {
                    tracing::error!(seq = record.seq, %error, "replay crisis receipt failed; state unchanged");
                }
            }
        }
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
fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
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
