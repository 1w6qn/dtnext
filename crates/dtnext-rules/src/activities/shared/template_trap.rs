use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::tables::ACTIVITY_TABLE;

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
    node["traps"][id]["count"].i64_or_zero()
}

#[derive(Debug, Clone)]
pub struct TrapUnlock {
    pub id: String,
    pub is_first: bool,
}

pub(in crate::activities) fn unlock_traps(
    state: &mut PlayerState, package: &Package, domain: &str, unlocks: &[(&str, &str)],
    auto_equip: Option<Record<'_>>, invalid: &str,
) -> RuleResult<Vec<TrapUnlock>> {
    let missions = some_or!(package.record(ACTIVITY_TABLE, "ActivityTrapMissions", domain)
        .and_then(|row| row.list("TrapMissions")), return Ok(Vec::new()));
    let catalogue = match auto_equip {
        Some(config) => Some(some_or!(config.list("TemplateTraps"), return Ok(Vec::new()))),
        None => None,
    };
    let path = ["templateTrap", "domains", domain];
    let current = state.get(&path);
    let mut next = match catalogue {
        Some(_) => current.clone().filter(|value| !value.is_null()).unwrap_or_else(|| json!({"squad": [], "traps": {}})),
        None => current.clone().unwrap_or_else(|| json!({"traps": {}, "squad": []})),
    };
    let mut first = !next["traps"].object_values().any(|trap| trap["count"].i64_or_zero() > 0);
    let mut granted = Vec::new();
    for &(mission, stage) in unlocks {
        if !stage_cleared(state, stage) {
            continue;
        }
        let rewards = some_or!(missions.records()
            .find(|row| row.str("Key") == Some(mission))
            .and_then(|row| row.table("Value"))
            .and_then(|row| row.list("Rewards")), continue);
        for reward in rewards.records() {
            let (id, count) = some_or!(reward.str("Id").zip(reward.i64("Count")), continue);
            if count <= 0 || trap_count(&next, id) > 0
                || catalogue.is_some_and(|traps| !traps.records().any(|row| row.str("Key") == Some(id)))
            {
                continue;
            }
            next.get_mut("traps").and_then(Value::as_object_mut).or_internal(invalid)?
                .insert(id.to_owned(), json!({"count": count}));
            granted.push(TrapUnlock { id: id.to_owned(), is_first: first });
            first = false;
        }
    }
    // 积雪清理系统需要已装备的首项，客户端才会显示为已解锁。
    if let Some(traps) = catalogue.filter(|_| !next["squad"][0].as_str().is_some_and(|id| trap_count(&next, id) > 0)) {
        if let Some(id) = traps.records().filter_map(|row| row.str("Key")).find(|id| trap_count(&next, id) > 0) {
            next["squad"] = json!([id]);
        }
    }
    if current.as_ref() != Some(&next) {
        state.set_value(&path, next)?;
    }
    Ok(granted)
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
    if let Some(domain) = domain.map(str::trim) {
        type Validator = fn(&mut PlayerState, &Package, i64, &[String]) -> bool;
        let validator: Option<Validator> = match domain {
            crate::act32side::ID => Some(crate::act32side::valid_trap_squad),
            crate::act46side::battle::TRAP_DOMAIN => Some(crate::act46side::battle::valid_trap_squad),
            crate::act55side::TRAP_DOMAIN => Some(crate::act55side::valid_trap_squad),
            _ => None,
        };
        if let Some(valid) = validator {
            if !package.zip(squad).is_some_and(|(package, squad)| valid(state, package, now, squad)) {
                return Ok(rejected());
            }
        }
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
