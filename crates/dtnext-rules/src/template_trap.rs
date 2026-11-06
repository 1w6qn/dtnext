//! /templateTrap/setTrapSquad —— 陷阱队写档。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/templateTrap：
//! - trapDomainId / trapSquad 缺失（或类型不符）时返回业务失败（路由回
//!   {result:1, ...player.delta}），不写档；
//! - 存档里已建模 templateTrap.domains 但缺少该领域时同样返回业务失败（参考实现
//!   修复前的 TypeError→500 有实测记录，这里按修复后语义 fail-closed）；
//! - 成功时把 trapSquad 写进 templateTrap.domains[trapDomainId].squad 并回显请求值。
//!
//! templateTrap 分区整体读改写：陷阱数量/队伍是嵌套对象，状态层对非整数 JSON 落
//! Raw 叶子，按子路径写会报 hits a non-object。

use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// 设置结果：applied=false 表示业务失败（HTTP 200 + result:1，不写档）；
/// changed=false 表示与存档一致（不产生 delta，也不需要 WAL 记录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrapSquadOutcome {
    pub applied: bool,
    pub changed: bool,
}

fn rejected() -> TrapSquadOutcome {
    TrapSquadOutcome {
        applied: false,
        changed: false,
    }
}

/// 设置陷阱队：写 templateTrap.domains[trapDomainId].squad。
pub fn set_trap_squad(
    state: &mut PlayerState,
    trap_domain_id: Option<&str>,
    trap_squad: Option<&[String]>,
) -> Result<TrapSquadOutcome, RuleError> {
    let Some(domain_id) = trap_domain_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(rejected());
    };
    let Some(squad) = trap_squad else {
        return Ok(rejected());
    };
    let Some(mut root) = state.get(&["templateTrap"]) else {
        return Ok(rejected());
    };
    if !root.is_object() {
        return Ok(rejected());
    }
    let Some(domains) = root.get_mut("domains").and_then(Value::as_object_mut) else {
        return Ok(rejected());
    };
    let Some(domain) = domains.get_mut(domain_id).and_then(Value::as_object_mut) else {
        return Ok(rejected());
    };
    let next = Value::Array(squad.iter().cloned().map(Value::String).collect());
    if domain.get("squad") == Some(&next) {
        return Ok(TrapSquadOutcome {
            applied: true,
            changed: false,
        });
    }
    domain.insert("squad".to_string(), next);
    state.set_value(&["templateTrap"], root)?;
    Ok(TrapSquadOutcome {
        applied: true,
        changed: true,
    })
}
