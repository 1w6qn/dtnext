use std::collections::BTreeMap;

use dtnext_data::Package;
use serde_json::{Map, Value};

use super::squad::Squad;

pub(super) struct Evaluation<'a> {
    score: &'a [i64; 6],
    slots: &'a [String],
    stats: Option<&'a Value>,
    extra: Option<&'a Map<String, Value>>,
    professions: Option<BTreeMap<String, i64>>,
    deployments: Option<i64>,
}

impl<'a> Evaluation<'a> {
    pub fn new(
        package: Option<&Package>,
        squad: Squad<'_>,
        slots: &'a [String],
        score: &'a [i64; 6],
        stats: Option<&'a Value>,
    ) -> Self {
        Self {
            score,
            slots,
            stats,
            extra: stats.and_then(|stats| stats["extraBattleInfo"].as_object()),
            professions: package.map(|package| squad.profession_counts(package)),
            deployments: deployments(stats),
        }
    }

    pub fn earned(&self, detail: &Value) -> Vec<String> {
        let Some(comments) = detail["commentDataMap"].as_object() else {
            return Vec::new();
        };
        let mut earned = comments
            .values()
            .filter_map(|comment| {
                let id = comment["id"].as_str()?;
                let order = comment["sortId"].as_i64()?;
                let condition = comment["condition"].as_str()?;
                let params = comment["paramList"]
                    .as_array()?
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<Vec<_>>>()?;
                self.matches(condition, &params).then_some((order, id))
            })
            .collect::<Vec<_>>();
        earned.sort_unstable();
        earned.into_iter().map(|(_, id)| id.to_owned()).collect()
    }

    fn matches(&self, condition: &str, params: &[&str]) -> bool {
        match (condition, params) {
            ("PassWithDimensionScoreMore", [dimensions, limit]) => {
                at_least(dimension_score(self.score, dimensions), limit)
            }
            ("PassWithSpecProf", [kind, limit]) => {
                let count = self
                    .professions
                    .as_ref()
                    .map(|counts| counts.get(*kind).copied().unwrap_or_default());
                at_least(count, limit)
            }
            ("PassWithDeployLess", [limit]) => at_most(self.deployments, limit),
            ("PassWithDeployMore", [limit]) => at_least(self.deployments, limit),
            ("PassWithEventLess", [event, limit]) => at_most(event_count(self.extra, event), limit),
            ("PassWithEventMore", [event, limit]) => {
                at_least(event_count(self.extra, event), limit)
            }
            ("PassWithAttrExistMore", ["COST", limit]) => {
                at_least(deploy_cost_max(self.extra), limit)
            }
            ("PassWithAttrAllLess", ["HP_RATIO", limit]) => all_leak_hp_at_most(self.extra, limit),
            ("KillWithSpecSlot", [slot, "1", enemy, limit]) => {
                self.slots.iter().any(|selected| selected == slot)
                    && at_least(killed(self.stats, enemy), limit)
            }
            _ => false,
        }
    }

    pub fn left_hp(&self) -> Option<i64> {
        number(self.stats?.get("leftHp")?).filter(|value| i32::try_from(*value).is_ok())
    }
}

fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|value| *value >= 0)
}

fn at_least(value: Option<i64>, limit: &str) -> bool {
    matches!((value, limit.parse::<i64>()), (Some(value), Ok(limit)) if value >= limit)
}

fn at_most(value: Option<i64>, limit: &str) -> bool {
    matches!((value, limit.parse::<i64>()), (Some(value), Ok(limit)) if value <= limit)
}

fn dimension_score(score: &[i64; 6], dimensions: &str) -> Option<i64> {
    dimensions.split(';').try_fold(0i64, |sum, index| {
        sum.checked_add(*score.get(index.parse::<usize>().ok()?)?)
    })
}

fn deployments(stats: Option<&Value>) -> Option<i64> {
    stats?["charStats"]
        .as_array()?
        .iter()
        .try_fold(0i64, |sum, row| {
            let key = row.get("Key")?;
            let counter = key["counterType"].as_str()?;
            let id = key["charId"].as_str()?;
            if counter == "SPAWN" && id.starts_with("char_") {
                sum.checked_add(number(row.get("Value")?)?)
            } else {
                Some(sum)
            }
        })
}

fn event_count(extra: Option<&Map<String, Value>>, event: &str) -> Option<i64> {
    let extra = extra?;
    let final_cost = extra.get("SIMPLE,,COST").and_then(number);
    if event == "COST" {
        return final_cost;
    }
    // 客户端只累计发生过的事件。结束时写入的费用能区分零次和缺少危机战报。
    let mut matches = extra
        .iter()
        .filter(|(key, _)| key.rsplit(',').next() == Some(event));
    let Some((_, first)) = matches.next() else {
        return final_cost.map(|_| 0);
    };
    matches.try_fold(number(first)?, |sum, (_, entry)| {
        sum.checked_add(number(entry)?)
    })
}

fn deploy_cost_max(extra: Option<&Map<String, Value>>) -> Option<i64> {
    extra?
        .iter()
        .filter_map(|(key, count)| {
            let mut parts = key.split(',');
            if parts.next()? != "ATTRIBUTE"
                || !parts.next()?.starts_with("char_")
                || parts.next()? != "COST"
                || number(count)? == 0
            {
                return None;
            }
            let cost = parts.next()?.parse::<i64>().ok()?;
            (parts.next().is_none() && cost >= 0).then_some(cost)
        })
        .max()
}

fn all_leak_hp_at_most(extra: Option<&Map<String, Value>>, limit: &str) -> bool {
    let (Some(extra), Ok(limit)) = (extra, limit.parse::<f64>()) else {
        return false;
    };
    let mut leaked = false;
    for (key, count) in extra {
        let mut parts = key.split(',');
        if parts.next() != Some("ATTRIBUTE")
            || !parts.next().is_some_and(|id| id.starts_with("enemy_"))
            || parts.next() != Some("HP_RATIO")
        {
            continue;
        }
        match number(count) {
            Some(0) => continue,
            None => return false,
            Some(_) => {}
        }
        let ratio = parts.next().and_then(|part| part.parse::<f64>().ok());
        if parts.next().is_some() || !ratio.is_some_and(|ratio| (0.0..=limit).contains(&ratio)) {
            return false;
        }
        leaked = true;
    }
    leaked
}

fn killed(stats: Option<&Value>, enemy: &str) -> Option<i64> {
    stats?["enemyStats"]
        .as_array()?
        .iter()
        .try_fold(0i64, |sum, row| {
            let key = row.get("Key")?;
            let id = key["enemyId"].as_str()?;
            let counter = key["counterType"].as_str()?;
            if id == enemy && matches!(counter, "HP_ZERO" | "FALLDOWN") {
                sum.checked_add(number(row.get("Value")?)?)
            } else {
                Some(sum)
            }
        })
}
