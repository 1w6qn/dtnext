use dtnext_rules_core::prelude::*;

// applied=false 表示业务拒绝，changed=false 也可能是重复提交同一编队。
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
    let consts = some_or!(config.table("TrapConstData"), return false);
    let maximum = some_or!(consts.i64("TrapMaximum").and_then(|value| usize::try_from(value).ok()), return false);
    if squad.len() > maximum || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true)) {
        return false;
    }
    let (Some(traps), Some(owned)) = (config.list("TemplateTraps"), state.get(domain)) else {
        return false;
    };
    squad.iter().enumerate().all(|(index, id)| {
        !squad[..index].contains(id)
            && trap_count(&owned, id) > 0
            && traps.records()
                .any(|row| row.str("Key") == Some(id))
    })
}

pub fn submit_trap_squad(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    domain: Option<&str>,
    squad: Option<&[String]>,
) -> RuleResult<TrapSquadOutcome> {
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

pub fn set_trap_squad(
    state: &mut PlayerState,
    trap_domain_id: Option<&str>,
    trap_squad: Option<&[String]>,
) -> RuleResult<TrapSquadOutcome> {
    let domain_id = some_or!(trap_domain_id.map(str::trim).filter(|id| !id.is_empty()), return Ok(rejected()));
    let squad = some_or!(trap_squad, return Ok(rejected()));
    let mut root = some_or!(state.get(&["templateTrap"]), return Ok(rejected()));
    if !root.is_object() {
        return Ok(rejected());
    }
    let domains = some_or!(root.get_mut("domains").and_then(Value::as_object_mut), return Ok(rejected()));
    let domain = some_or!(domains.get_mut(domain_id).and_then(Value::as_object_mut), return Ok(rejected()));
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
