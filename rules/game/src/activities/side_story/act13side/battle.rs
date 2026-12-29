use crate::activities::missions::stage_records;
use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::battle_stats;
use dtnext_rules_core::prelude::*;

pub(crate) fn adjust_stage_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, "act13side_", super::CURRENCIES, || {
        super::playing_id(round.package, round.started_at)
    });
}

pub(crate) fn record_win(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stars: i64,
    stats: &Value,
    squad: &Value,
) -> RuleResult {
    let own_squad = dtnext_rules_core::squad::squad_char_stats(state, squad);
    super::on_win(state, package, now, stage_id, stars, |params| {
        daily_matches(params, stage_id, stars, stats, &own_squad)
    })
}

fn daily_matches(
    params: &[String],
    stage_id: &str,
    stars: i64,
    stats: &Value,
    own_squad: &[(String, i64, i64)],
) -> bool {
    let [condition, minimum_stars, stage, targets, rest @ ..] = params else {
        return false;
    };
    if stage != stage_id || !minimum_stars.parse::<i64>().is_ok_and(|min| stars >= min) {
        return false;
    }
    match (condition.as_str(), rest) {
        ("8" | "9", [event, threshold]) => stage_records::event_threshold(
            &stats["extraBattleInfo"], &stats["enemyStats"], targets, event, threshold, condition == "8",
        ),
        ("12", []) => targets.split('^')
            .all(|target| char_count(stats, target, "DEAD") == Some(0)),
        ("13", [threshold]) => {
            let Ok(threshold) = threshold.parse::<i64>() else {
                return false;
            };
            let total = targets.split('^').try_fold(0i64, |sum, target| {
                // 助战不在开战凭证的自有编队槽位中。
                let owned = own_squad.iter().any(|(id, _, _)| id == target);
                let count = if owned {
                    char_count(stats, target, "SPAWN")?
                } else {
                    0
                };
                Some(sum.saturating_add(count))
            });
            total.is_some_and(|count| threshold > 0 && count >= threshold)
        }
        _ => false,
    }
}

fn char_count(stats: &Value, target: &str, event: &str) -> Option<i64> {
    battle_stats::required_total(&stats["charStats"], |key| {
        key["charId"] == target && battle_stats::char_counter(key) == Some(event)
    })
}
