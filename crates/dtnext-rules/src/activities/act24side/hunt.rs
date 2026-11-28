use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use super::{content, COLLAB_SEQUEL, TYPE};
use crate::RuleError;

pub(crate) fn record_encounters(
    state: &mut PlayerState,
    package: &Package,
    stats: &Value,
) -> Result<(), RuleError> {
    let entries = content::hunt_entries(package, COLLAB_SEQUEL)
        .ok_or_else(|| RuleError::internal("泡影苍霆猎人笔记配置无效"))?;
    let base_enemy = |id: &str| {
        entries
            .get_key_value(id)
            .or_else(|| {
                let (base, variant) = id.rsplit_once('_')?;
                variant.parse::<u32>().ok()?;
                entries.get_key_value(base)
            })
            .map(|(&key, _)| key)
    };

    let mut encounters = BTreeMap::<_, i64>::new();
    if let Some(enemy_list) = stats["enemyList"].as_object() {
        for enemy in enemy_list.keys().filter_map(|id| base_enemy(id)) {
            encounters.entry(enemy).or_default();
        }
    }
    for entry in stats["enemyStats"].as_array().into_iter().flatten() {
        let key = &entry["Key"];
        let Some(enemy) = key["enemyId"].as_str().and_then(base_enemy) else {
            continue;
        };
        let killed = encounters.entry(enemy).or_default();
        if matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
            && key["isInvalidKilled"].as_bool() != Some(true)
            && key["isInvalidKilled"].as_i64().unwrap_or_default() == 0
        {
            let count = entry["Value"]
                .as_i64()
                .or_else(|| entry["Value"].as_str()?.parse().ok())
                .unwrap_or_default()
                .max(0);
            *killed = killed.saturating_add(count);
        }
    }

    for (enemy, killed) in encounters {
        let dex = ["dexNav", "enemy", "enemies", enemy];
        if !state.contains(&dex) {
            state.set_i64(&dex, 1)?;
        }
        if killed > 0 {
            let path = [
                "activity",
                TYPE,
                COLLAB_SEQUEL,
                "hunt",
                "enemyKillCntStats",
                enemy,
            ];
            let previous = state.get_i64(&path).unwrap_or_default();
            state.set_i64(&path, previous.saturating_add(killed))?;
        }
    }
    Ok(())
}
