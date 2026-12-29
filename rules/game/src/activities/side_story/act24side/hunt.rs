use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use super::{content, COLLAB_SEQUEL, TYPE};

pub(crate) fn record_encounters(
    state: &mut PlayerState,
    package: &Package,
    stats: &Value,
    runs: i64,
) -> RuleResult {
    let entries = content::hunt_entries(package, COLLAB_SEQUEL).or_internal("泡影苍霆猎人笔记配置无效")?;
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
    for entry in stats["enemyStats"].array_items() {
        let key = &entry["Key"];
        let enemy = some_or!(key["enemyId"].as_str().and_then(base_enemy), continue);
        let killed = encounters.entry(enemy).or_default();
        if dtnext_rules_core::battle_stats::enemy_killed(key) {
            let count = dtnext_rules_core::mission::battle_stat_count(&entry["Value"]);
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
            let previous = state.get_i64_or_zero(&path);
            state.set_i64(&path, previous.saturating_add(killed.saturating_mul(runs)))?;
        }
    }
    Ok(())
}
