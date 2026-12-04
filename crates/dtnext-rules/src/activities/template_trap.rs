//! 陷阱队写档。活动规则决定领域开放时间及可编入的陷阱。

use dtnext_data::{Package, Record};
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

pub(crate) fn trap_count(node: &Value, id: &str) -> i64 {
    node.get("traps")
        .and_then(|traps| traps.get(id))
        .and_then(|trap| trap.get("count"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

pub(crate) fn valid_template_squad(
    state: &mut PlayerState,
    config: Record<'_>,
    domain: &[&str],
    squad: &[String],
) -> bool {
    let Some(consts) = config.table("TrapConstData") else {
        return false;
    };
    let Some(maximum) = consts.i64("TrapMaximum").and_then(|value| usize::try_from(value).ok())
    else {
        return false;
    };
    if squad.len() > maximum || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true)) {
        return false;
    }
    let (Some(traps), Some(owned)) = (config.list("TemplateTraps"), state.get(domain)) else {
        return false;
    };
    squad.iter().enumerate().all(|(index, id)| {
        !squad[..index].contains(id)
            && trap_count(&owned, id) > 0
            && (0..traps.len())
                .filter_map(|i| traps.table(i))
                .any(|row| row.str("Key") == Some(id))
    })
}

pub fn submit_trap_squad(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    domain: Option<&str>,
    squad: Option<&[String]>,
) -> Result<TrapSquadOutcome, RuleError> {
    if domain.map(str::trim) == Some(crate::act32side::ID)
        && !package.zip(squad).is_some_and(|(package, squad)| {
            crate::act32side::valid_trap_squad(state, package, now, squad)
        })
    {
        return Ok(rejected());
    }
    if domain.map(str::trim) == Some(crate::act46side::battle::TRAP_DOMAIN)
        && !package.zip(squad).is_some_and(|(package, squad)| {
            crate::act46side::battle::valid_trap_squad(state, package, now, squad)
        })
    {
        return Ok(rejected());
    }
    if domain.map(str::trim) == Some(crate::act55side::TRAP_DOMAIN)
        && !package.zip(squad).is_some_and(|(package, squad)| {
            crate::act55side::valid_trap_squad(state, package, now, squad)
        })
    {
        return Ok(rejected());
    }
    if let Some(domain) = domain.map(str::trim) {
        if (domain == crate::football::TRAP_DOMAIN
            || package.is_some_and(|package| crate::football::training::owns_domain(package, domain)))
            && !package.zip(squad).is_some_and(|(package, squad)| {
                crate::football::training::valid_squad(state, package, now, domain, squad)
            })
        {
            return Ok(rejected());
        }
    }
    set_trap_squad(state, domain, squad)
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
