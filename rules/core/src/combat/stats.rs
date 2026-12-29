use crate::prelude::*;

pub fn nonnegative_stat(value: &Value) -> Option<i64> {
    json_integer(value).filter(|&count| count >= 0)
}

// 上限目标需要区分无关事件和生命比例缺失或无效的事件。
pub fn hp_ratio(key: &str) -> Option<(&str, Option<f64>)> {
    let (id, rest) = key.strip_prefix("ATTRIBUTE,")?.split_once(',')?;
    let mut fields = rest.split(',');
    if fields.next()? != "HP_RATIO" {
        return None;
    }
    let ratio = fields.next().and_then(|v| v.parse::<f64>().ok())
        .filter(|v| fields.next().is_none() && (0.0..=1.0).contains(v));
    Some((id, ratio))
}

pub fn char_counter(key: &Value) -> Option<&str> {
    let kind = &key["counterType"];
    match kind.as_i64() {
        Some(0) => Some("SPAWN"),
        Some(1) => Some("DEAD"),
        Some(2) => Some("WITHDRAW"),
        _ => kind.as_str(),
    }
}

pub fn enemy_counter(key: &Value) -> Option<&str> {
    let kind = &key["counterType"];
    let name = match kind.as_i64() {
        Some(0) => "HP_ZERO",
        Some(1) => "FALLDOWN",
        Some(2) => "REACH_EXIT",
        Some(3) => "ENCOUNTER",
        Some(4) => "DEADLIKE_REACH_EXIT",
        _ => kind.as_str()?,
    };
    if defeat_event(name) {
        let invalid = &key["isInvalidKilled"];
        if invalid == true || json_integer(invalid).is_some_and(|flag| flag != 0) {
            return None;
        }
    }
    Some(name)
}

fn fall_event(event: &str) -> bool {
    matches!(event, "fall_down" | "falldown" | "FALLDOWN")
}

fn defeat_event(kind: &str) -> bool {
    matches!(kind, "HP_ZERO" | "KILL") || fall_event(kind)
}

pub fn enemy_fell(key: &Value) -> bool {
    enemy_counter(key).is_some_and(fall_event)
}

pub fn enemy_killed(key: &Value) -> bool {
    enemy_counter(key).is_some_and(defeat_event)
}

pub fn event_count(extra: &Value, enemies: &Value, unit: &str, event: &str) -> Option<i64> {
    let simple = |name: &str| extra.get(format!("SIMPLE,{unit},{name}"));
    let fall = fall_event(event);
    // BattleLogger 用 fall_down 记录坠落，同一次也会记入 enemyStats。
    if let Some(value) = simple(event).or_else(|| {
        if fall && event != "fall_down" { simple("fall_down") } else { None }
    }) {
        return nonnegative_stat(value);
    }
    if enemies.is_array() && (fall || event == "killed") {
        return required_total(enemies, |key| {
            key["enemyId"] == unit && if fall {
                enemy_fell(key)
            } else {
                enemy_killed(key)
            }
        });
    }
    extra.as_object().map(|_| 0)
}

// 陷阱是战场单位。同一次摧毁可同时出现在单位死亡、敌人统计和关卡事件里。
pub fn trap_defeats(extra: &Value, enemies: &Value, chars: &Value, id: &str) -> i64 {
    char_total(chars, "DEAD", |unit| unit == id)
        .max(enemy_total(enemies, "killed", |unit| unit == id))
        .max(event_count(extra, enemies, id, "killed").unwrap_or_default())
        .max(event_count(extra, enemies, id, "be_killed").unwrap_or_default())
}

// 同一事件可能同时有分项与总计。优先取分项，按逗号分隔的完整字段匹配。
pub fn extra_total(extra: &Value, event: &str) -> Option<i64> {
    let map = extra.as_object()?;
    let mut entries = map.iter()
        .filter(|(key, _)| key.contains(',') && key.split(',').any(|field| field == event))
        .peekable();
    if entries.peek().is_none() {
        return map.get(event).map_or(Some(0), nonnegative_stat);
    }
    entries.try_fold(0i64, |sum, (_, value)| Some(sum.saturating_add(nonnegative_stat(value)?)))
}

pub enum Distinct<'a> {
    Operator,
    Detail,
    Instance(&'a str),
}

pub fn distinct_count(extra: &Value, event: &str, by: Distinct<'_>) -> Option<i64> {
    let mut seen = std::collections::BTreeSet::new();
    for (key, value) in extra.as_object()? {
        let Some((fields, action)) = key.rsplit_once(',') else {
            if key == event { return None; }
            continue;
        };
        if action != event || nonnegative_stat(value)? == 0 {
            continue;
        }
        let mut fields = fields.split(',');
        let group = match by {
            Distinct::Operator => fields.find(|part| part.starts_with("char_"))?,
            Distinct::Detail => fields.next_back()?,
            Distinct::Instance(unit) => {
                if fields.next() != Some("DETAILED") || fields.next() != Some(unit) {
                    continue;
                }
                fields.next()?
            }
        };
        if group.is_empty() { return None; }
        seen.insert(group);
    }
    Some(seen.len() as i64)
}

fn counts<'a>(
    rows: &'a [Value],
    accept: impl Fn(&Value) -> bool + 'a,
) -> impl Iterator<Item = Option<i64>> + 'a {
    rows.iter()
        .filter(move |row| accept(&row["Key"]))
        .map(|row| nonnegative_stat(&row["Value"]))
}

// “不超过”类条件需要区分战报缺项与明确的零次。
pub fn required_total(rows: &Value, accept: impl Fn(&Value) -> bool) -> Option<i64> {
    counts(rows.as_array()?, accept).try_fold(0i64, |sum, value| Some(sum.saturating_add(value?)))
}

pub fn total(rows: &Value, accept: impl Fn(&Value) -> bool) -> i64 {
    counts(rows.as_array().map(Vec::as_slice).unwrap_or_default(), accept)
        .flatten()
        .fold(0, i64::saturating_add)
}

pub fn enemy_total(rows: &Value, counter: &str, accept: impl Fn(&str) -> bool) -> i64 {
    total(rows, |key| {
        let matches = if counter == "killed" {
            enemy_killed(key)
        } else {
            enemy_counter(key).is_some_and(|kind| counter.is_empty() || kind == counter)
        };
        matches && key["enemyId"].as_str().is_some_and(&accept)
    })
}

pub fn char_total(rows: &Value, counter: &str, accept: impl Fn(&str) -> bool) -> i64 {
    total(rows, |key| {
        char_counter(key) == Some(counter) && key["charId"].as_str().is_some_and(&accept)
    })
}
