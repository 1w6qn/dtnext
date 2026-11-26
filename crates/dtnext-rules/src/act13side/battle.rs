use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::battle::{StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::RuleError;

const ORIGINAL_TOKEN: &str = "act13side_token_model";
const RERUN_TOKEN: &str = "act13side_token_model_rep_1";

pub(crate) fn adjust_stage_drops(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    stars: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(number) = stage.stage_id.strip_prefix("act13side_") else {
        return;
    };
    let token = super::playing_id(package, now).map(|id| {
        if id == "act13side" {
            ORIGINAL_TOKEN
        } else {
            RERUN_TOKEN
        }
    });
    let first_amount = first_clear_tokens(number);
    let normal_amount = if stars == COMPLETE_STATE {
        stage.ap_cost
    } else {
        0
    };
    for (rewards, amount) in [(first, first_amount), (normal, normal_amount)] {
        rewards.retain_mut(|reward| {
            if !matches!(reward.id.as_str(), ORIGINAL_TOKEN | RERUN_TOKEN) {
                return true;
            }
            let Some(token) = token.filter(|_| amount > 0) else {
                return false;
            };
            if reward.id != token {
                reward.id = token.to_owned();
            }
            reward.count = amount;
            true
        });
    }
}

// 两期均用相同的首通数量。当前关卡表只有首通掉落的物品类型，数量取 PRTS 的两期关卡表。
fn first_clear_tokens(number: &str) -> i64 {
    match number {
        "01" | "02" | "03" | "s01" | "s02" | "s03" => 40,
        "04" | "05" | "ex01" | "ex02" => 50,
        "s04" => 60,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s05" => 80,
        "08" | "09" | "10" | "ex07" | "ex08" => 100,
        _ => 0,
    }
}

pub(crate) fn record_win(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stars: i64,
    stats: &Value,
    squad: &Value,
) -> Result<Vec<String>, RuleError> {
    let own_squad = crate::battle::squad_char_stats(state, squad);
    let mut matches = Vec::new();
    super::on_win(state, package, now, stage_id, stars, |id, params| {
        if daily_matches(params, stage_id, stars, stats, &own_squad) {
            matches.push(id.to_owned());
            return true;
        }
        false
    })?;
    Ok(matches)
}

pub(crate) fn replay_win(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stars: i64,
    matches: &[String],
) -> Result<(), RuleError> {
    super::on_win(state, package, now, stage_id, stars, |id, _| {
        matches.iter().any(|matched| matched == id)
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
                // 莫尼克与罗伊两个目标都必须被击败。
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
