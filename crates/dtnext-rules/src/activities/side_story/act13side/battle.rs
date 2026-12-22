use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use crate::activities::shared::sidestory::battle::clear_currency;

const ORIGINAL_TOKEN: &str = "act13side_token_model";
const RERUN_TOKEN: &str = "act13side_token_model_rep_1";

pub(crate) fn adjust_stage_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    if !stage.stage_id.starts_with("act13side_") {
        return;
    }
    clear_currency(&mut drops.first, &mut drops.normal, |id| {
        matches!(id, ORIGINAL_TOKEN | RERUN_TOKEN)
    });
    let Some(edition) = super::playing_id(package, started_at) else { return };
    let token = if edition == super::ORIGINAL { ORIGINAL_TOKEN } else { RERUN_TOKEN };
    drops.authored_currency(package, edition, &stage.stage_id, rank, token);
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
    let targets = targets.split('^');
    match (condition.as_str(), rest) {
        ("8" | "9", [event, threshold]) => {
            let Ok(threshold) = threshold.parse::<i64>() else {
                return false;
            };
            let at_least = condition == "8";
            let total = targets.into_iter().try_fold(0i64, |sum, target| {
                let count = event_count(stats, target, event)?;
                (!at_least || count > 0).then(|| sum.saturating_add(count))
            });
            total.is_some_and(|count| {
                if at_least {
                    count >= threshold
                } else {
                    count <= threshold
                }
            })
        }
        ("12", []) => targets
            .into_iter()
            .all(|target| char_count(stats, target, "DEAD", 1) == Some(0)),
        ("13", [threshold]) => {
            let Ok(threshold) = threshold.parse::<i64>() else {
                return false;
            };
            let total = targets.into_iter().try_fold(0i64, |sum, target| {
                // 助战不在开战凭证的自有编队槽位中。
                let owned = own_squad.iter().any(|(id, _, _)| id == target);
                let count = if owned {
                    char_count(stats, target, "SPAWN", 0)?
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

fn event_count(stats: &Value, target: &str, event: &str) -> Option<i64> {
    let extra = stats["extraBattleInfo"].as_object();
    if let Some(value) = extra.and_then(|info| info.get(&format!("SIMPLE,{target},{event}"))) {
        return value.as_i64().filter(|count| *count >= 0);
    }
    if event == "killed" && target.starts_with("enemy_") {
        // 部分敌人的死亡只记在敌人计数器中。地形击杀也计入，漏怪不计入。
        if let Some(rows) = stats["enemyStats"].as_array() {
            return rows
                .iter()
                .filter(|row| {
                    let key = &row["Key"];
                    let counter = &key["counterType"];
                    key["enemyId"].as_str() == Some(target)
                        && (matches!(counter.as_str(), Some("HP_ZERO" | "FALLDOWN"))
                            || matches!(counter.as_i64(), Some(0 | 1)))
                })
                .try_fold(0i64, add_row_count);
        }
    }
    // 一份完整事件表中没有该事件表示 0 次，缺整张表则无法证明零次。
    extra.map(|_| 0)
}

fn char_count(stats: &Value, target: &str, event: &str, counter_id: i64) -> Option<i64> {
    stats["charStats"]
        .as_array()?
        .iter()
        .filter(|row| {
            let key = &row["Key"];
            let counter = &key["counterType"];
            key["charId"].as_str() == Some(target)
                && (counter.as_str() == Some(event) || counter.as_i64() == Some(counter_id))
        })
        .try_fold(0i64, add_row_count)
}

fn add_row_count(sum: i64, row: &Value) -> Option<i64> {
    let value = row["Value"].as_i64().filter(|count| *count >= 0)?;
    Some(sum.saturating_add(value))
}
