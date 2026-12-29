use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::char_profession;
use dtnext_rules_core::medal::stat_number;

pub(super) fn matches(package: &Package, task: &str, stats: &Value, own: &[String]) -> bool {
    let extra = &stats["extraBattleInfo"];
    // TaskData 记录关卡及目标文案，战报统计键由关卡装置的日志动作写入。
    match task {
        "mission_1_1" | "mission_1_2" | "mission_2_2" | "mission_3_1" => true,
        "mission_1_3" => simple_count(extra, "trap_awake_sleep_tile", Some("trap_236_hlnpcs")) >= 5,
        "mission_4_3" => simple_count(extra, "trap_awake_sleep_tile", Some("trap_237_hlnpcb")) >= 1,
        "mission_2_3" | "mission_4_1" => {
            simple_count(extra, "character_deploy_sleep_tile", None) >= 2
        }
        "mission_2_1" => deployed(package, &stats["charStats"], own, "SNIPER"),
        "mission_3_2" => deployed(package, &stats["charStats"], own, "SPECIAL"),
        "mission_3_3" => deployed(package, &stats["charStats"], own, "TANK"),
        "mission_4_2" => deployed(package, &stats["charStats"], own, "WARRIOR"),
        _ => false,
    }
}

fn deployed(package: &Package, stats: &Value, own: &[String], profession: &str) -> bool {
    stats.array_items().any(|row| {
        let key = &row["Key"];
        let id = some_or!(key["charId"].as_str(), return false);
        dtnext_rules_core::battle_stats::char_counter(key) == Some("SPAWN")
            && stat_number(row.get("Value")) > 0
            && own.iter().any(|char_id| char_id == id)
            && char_profession(package, id).as_deref() == Some(profession)
    })
}

fn simple_count(stats: &Value, label: &str, target: Option<&str>) -> i64 {
    stats.object_entries()
        .filter_map(|(key, value)| {
            let mut parts = key.split(',');
            let (Some("SIMPLE"), Some(id), Some(stat), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            (stat == label && target.map_or_else(|| id.starts_with("char_"), |target| id == target))
                .then_some(stat_number(Some(value)).max(0))
        })
        .fold(0, i64::saturating_add)
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::activity::main_entry_cleared as unlocked;
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act42side::content;

    pub(crate) fn claim_open(state: &mut PlayerState, pkg: &Package, now: i64, edition: &str) -> bool {
        content::edition_at(pkg, now, true) == Some(edition) && unlocked(state)
    }

    pub(crate) fn refresh_gunsmith_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> RuleResult {
        let edition = some_or!(content::edition_at(pkg, now, true), return Ok(()));
        if !unlocked(state) {
            return Ok(());
        }
        stage::clear::ClearRule::Ranked.apply(state, pkg, edition, None)
    }

    pub(crate) fn record_gunsmith_battle(
        state: &mut PlayerState,
        pkg: &Package,
        edition: &str,
        stage: &str,
        rank: i64,
        runs: i64,
    ) -> RuleResult {
        if !crate::act42side::stage_belongs(stage) || !matches!(rank, 2 | 3) || !unlocked(state) {
            return Ok(());
        }
        stage::clear::ClearRule::Ranked.apply(state, pkg, edition, Some((stage, rank, runs)))
    }
}
