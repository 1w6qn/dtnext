use dtnext_data::Package;
use serde_json::{Map, Value};

use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE};

pub(super) fn evaluate(
    package: Option<&Package>,
    detail: &Value,
    score: &[i64; 6],
    slots: &[String],
    stats: Option<&Value>,
    squad: &[Value],
    assist: Option<&Value>,
) -> Vec<String> {
    let Some(comments) = detail["commentDataMap"].as_object() else {
        return Vec::new();
    };
    let mut earned = Vec::new();
    for comment in comments.values() {
        let (Some(id), Some(order)) = (comment["id"].as_str(), comment["sortId"].as_i64()) else {
            continue;
        };
        let Some(params) = comment["paramList"].as_array() else {
            continue;
        };
        let Some(params) = params.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let extra = stats.and_then(|stats| stats["extraBattleInfo"].as_object());
        let matched = match (comment["condition"].as_str(), params.as_slice()) {
            (Some("PassWithDimensionScoreMore"), [dimensions, limit]) => {
                at_least(dimension_score(score, dimensions), limit)
            }
            (Some("PassWithSpecProf"), [kind, limit]) => {
                at_least(profession_count(package, squad, assist, kind), limit)
            }
            (Some("PassWithDeployLess"), [limit]) => at_most(deployments(stats), limit),
            (Some("PassWithDeployMore"), [limit]) => at_least(deployments(stats), limit),
            (Some("PassWithEventLess"), [event, limit]) => {
                at_most(event_count(extra, event), limit)
            }
            (Some("PassWithEventMore"), [event, limit]) => {
                at_least(event_count(extra, event), limit)
            }
            (Some("PassWithAttrExistMore"), ["COST", limit]) => {
                at_least(deploy_cost_max(extra), limit)
            }
            (Some("PassWithAttrAllLess"), ["HP_RATIO", limit]) => all_leak_hp_at_most(extra, limit),
            (Some("KillWithSpecSlot"), [slot, "1", enemy, limit]) => {
                slots.iter().any(|selected| selected == slot)
                    && at_least(killed(stats, enemy), limit)
            }
            _ => false,
        };
        if matched {
            earned.push((order, id));
        }
    }
    earned.sort_unstable();
    earned.into_iter().map(|(_, id)| id.to_owned()).collect()
}

pub(super) fn left_hp(stats: Option<&Value>) -> Option<i64> {
    number(stats?.get("leftHp")?).filter(|value| i32::try_from(*value).is_ok())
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

fn profession_count(
    package: Option<&Package>,
    squad: &[Value],
    assist: Option<&Value>,
    kind: &str,
) -> Option<i64> {
    let package = package?;
    let count = squad
        .iter()
        .chain(assist)
        .filter_map(|operator| {
            let id = operator["charId"].as_str()?;
            let profile = operator["currentTmpl"]
                .as_str()
                .filter(|profile| !profile.is_empty())
                .unwrap_or(id);
            let row = package
                .record(CHARACTER_TABLE, CHARS_CONTAINER, profile)
                .or_else(|| package.record(CHAR_PATCH_TABLE, "PatchChars", profile))?;
            row.str("Profession").or_else(|| {
                package.enum_name(crate::quest::PROFESSION_ENUM, row.i64("Profession")?)
            })
        })
        .filter(|profession| *profession == kind)
        .count();
    i64::try_from(count).ok()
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
        if number(count) == Some(0) {
            continue;
        }
        let ratio = parts.next().and_then(|part| part.parse::<f64>().ok());
        if number(count).is_none()
            || parts.next().is_some()
            || !ratio.is_some_and(|ratio| (0.0..=limit).contains(&ratio))
        {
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
