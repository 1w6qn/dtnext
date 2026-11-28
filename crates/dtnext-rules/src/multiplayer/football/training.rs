use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

use super::content::{cups, entries, rows, Cup, TABLE};
use super::{entry_open, TrapUnlock, TYPE};

fn config<'a>(package: &'a Package, domain: &str) -> Option<Record<'a>> {
    package.record(TABLE, "ActivityTraps", domain)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    cup: &Cup<'_>,
) -> Result<Vec<TrapUnlock>, RuleError> {
    let Some(config) = config(package, cup.trap_domain) else {
        return Ok(Vec::new());
    };
    let path = ["templateTrap", "domains", cup.trap_domain];
    let current = state.get(&path);
    let mut next = current
        .clone()
        .filter(|value| !value.is_null())
        .unwrap_or_else(|| json!({"traps": {}, "squad": []}));
    let traps = next["traps"]
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("阵地足球训练效果存档无效"))?;
    let mut unlocked = traps
        .values()
        .any(|row| row["count"].as_i64().unwrap_or(0) > 0);
    let missions = package
        .record(TABLE, "ActivityTrapMissions", cup.trap_domain)
        .and_then(|row| row.list("TrapMissions"));
    let mut unlocks = Vec::new();

    for (stage_id, stage) in cup.stages() {
        let Some(id) = stage.str("UnlockBuffId").filter(|id| !id.is_empty()) else {
            continue;
        };
        if state
            .get_i64(&["dungeon", "stages", stage_id, "state"])
            .unwrap_or(0)
            < 2
            || traps
                .get(id)
                .and_then(|row| row["count"].as_i64())
                .unwrap_or(0)
                > 0
        {
            continue;
        }
        let count = entries(config.list("TemplateTraps"))
            .find(|(key, _)| *key == id)
            .and_then(|(_, row)| row.str("TrapTaskId"))
            .and_then(|mission| entries(missions).find(|(key, _)| *key == mission))
            .and_then(|(_, mission)| {
                rows(mission.list("Rewards")).find(|reward| reward.str("Id") == Some(id))
            })
            .and_then(|reward| reward.i64("Count"))
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::internal("阵地足球训练效果缺少解锁奖励"))?;
        traps.insert(id.to_owned(), json!({"count": count}));
        unlocks.push(TrapUnlock {
            domain_id: cup.trap_domain.to_owned(),
            id: id.to_owned(),
            is_first: !unlocked,
        });
        unlocked = true;
    }
    if current.as_ref() != Some(&next) {
        state.set_value(&path, next)?;
    }
    if unlocked {
        state.set_value(&["activity", TYPE, cup.id, "isBuffUnlocked"], json!(true))?;
    }
    Ok(unlocks)
}

pub(crate) fn owns_domain(package: &Package, domain: &str) -> bool {
    cups(package).any(|cup| cup.trap_domain == domain)
}

pub(crate) fn valid_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    domain: &str,
    squad: &[String],
) -> bool {
    if !entry_open(state) || !cups(package).any(|cup| cup.trap_domain == domain && cup.playing(now))
    {
        return false;
    }
    let Some(config) = config(package, domain) else {
        return false;
    };
    let Some(consts) = config.table("TrapConstData") else {
        return false;
    };
    let max = consts
        .i64("TrapMaximum")
        .and_then(|count| usize::try_from(count).ok());
    if max.is_none_or(|max| squad.len() > max)
        || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true))
    {
        return false;
    }
    squad.iter().enumerate().all(|(index, id)| {
        !squad[..index].contains(id)
            && entries(config.list("TemplateTraps")).any(|(key, _)| key == id)
            && state
                .get_i64(&["templateTrap", "domains", domain, "traps", id, "count"])
                .unwrap_or(0)
                > 0
    })
}
