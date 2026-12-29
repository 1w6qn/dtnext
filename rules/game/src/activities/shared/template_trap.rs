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

fn trap_count(state: &mut PlayerState, domain: &str, id: &str) -> i64 {
    state.get_i64_or_zero(&["templateTrap", "domains", domain, "traps", id, "count"])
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
    if catalogue.is_some() {
        state.set_if_missing_or_null(&path, || json!({"squad": [], "traps": {}}))?;
    } else {
        state.set_if_missing(&path, || json!({"traps": {}, "squad": []}))?;
    }
    let owned = state.object_rows(&["templateTrap", "domains", domain, "traps"]);
    let valid = owned.is_some();
    let mut first = !owned.into_iter().flatten().any(|(_, trap)| trap.get_i64_or_zero("count") > 0);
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
            if count <= 0 || trap_count(state, domain, id) > 0
                || catalogue.is_some_and(|traps| !traps.records().any(|row| row.str("Key") == Some(id)))
            {
                continue;
            }
            RuleError::internal_if(!valid, invalid)?;
            state.set_value_with_delta_root(&path, &["traps", id], json!({"count": count}))?;
            granted.push(TrapUnlock { id: id.to_owned(), is_first: first });
            first = false;
        }
    }
    // 积雪清理系统需要已装备的首项，客户端才会显示为已解锁。
    if let Some(traps) = catalogue {
        let equipped = state.get(&["templateTrap", "domains", domain, "squad"]);
        let ready = equipped.as_ref().and_then(|squad| squad[0].as_str())
            .is_some_and(|id| trap_count(state, domain, id) > 0);
        if !ready {
            if let Some(id) = traps.records().filter_map(|row| row.str("Key"))
                .find(|id| trap_count(state, domain, id) > 0)
            {
                state.set_value_with_delta_root(&path, &["squad"], json!([id]))?;
            }
        }
    }
    Ok(granted)
}

pub(crate) fn valid_template_squad(
    state: &mut PlayerState,
    config: Record<'_>,
    domain: &str,
    squad: &[String],
) -> bool {
    let consts = some_or!(config.table("TrapConstData"), return false);
    let maximum = some_or!(consts.i64("TrapMaximum").and_then(|value| usize::try_from(value).ok()), return false);
    if squad.len() > maximum || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true)) {
        return false;
    }
    let Some(traps) = config.list("TemplateTraps") else {
        return false;
    };
    if !state.contains(&["templateTrap", "domains", domain]) {
        return false;
    }
    squad.iter().enumerate().all(|(index, id)| {
        !squad[..index].contains(id)
            && trap_count(state, domain, id) > 0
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
    let domain = some_or!(state.object_row(&["templateTrap", "domains", domain_id])
        .filter(|row| row.is_object()), return Ok(rejected()));
    let next = json!(squad);
    let changed = domain.get_value("squad").as_ref() != Some(&next);
    if changed {
        state.set_value_with_delta_root(&["templateTrap"], &["domains", domain_id, "squad"], next)?;
    }
    Ok(TrapSquadOutcome { applied: true, changed })
}
