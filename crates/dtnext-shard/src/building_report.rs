//! 基建交付任务与副手报告的日聚合。

use super::*;

/// 副手报告（/building/getAssistReport）的 dnExt 日聚合状态。
///
/// 官服实测（2026-11-12 受控实验）：报告**日内冻结**——当天结算制造/交付订单后响应逐字节不变；
/// 只有跨过 04:00 日界，刚结束的游戏日才被结算成新桶。因此这里分两层：
/// - `dnExt.building.assistReport.cur`：当前游戏日（最近一次日界之后）的累计，不直接下发；
/// - `dnExt.building.assistReport.days.<ts>`：已结算桶，`ts` 用该游戏日**结束**的 04:00 日界。
/// 读端返回 `boundary(now)` 起连续 4 个 ts（= 最近 4 个刚结束的游戏日）；缺桶返回空对象/空数组，
/// 不伪造历史。`dnExt` 不进 `user_bytes` / `playerDataDelta`。
const ASSIST_REPORT_CUR: [&str; 3] = ["building", "assistReport", "cur"];
const ASSIST_REPORT_DAYS: [&str; 3] = ["building", "assistReport", "days"];
/// 报告窗口：刚结束的一天 + 前 3 天（与官服 4 桶一致）。
const ASSIST_REPORT_DAY_SPAN: i64 = 4;

fn assist_report_day_boundary(now: i64) -> i64 {
    const DAILY_REFRESH_OFFSET_SECS: i64 = 4 * 3600;
    (now + DAILY_REFRESH_OFFSET_SECS).div_euclid(86_400) * 86_400 - DAILY_REFRESH_OFFSET_SECS
}

fn assist_report_empty() -> serde_json::Value {
    serde_json::json!({ "manufacture": {}, "trading": {}, "favor": {} })
}

/// 等到（必要时创建/推进）当前游戏日的 `cur`，并把刚结束的游戏日结算进 `days`。
///
/// 返回当前游戏日起点日界；跨多日只结算一次（按自然结束日 `start + 86400` 记账，中间缺失的
/// 日界不伪造桶），窗口外旧桶就地清理。
fn assist_report_advance(
    state: &mut PlayerState,
    now: i64,
    previous_roster: Option<&[(i64, f64)]>,
) -> Option<i64> {
    let boundary = assist_report_day_boundary(now);
    let cur = dtnext_rules::ext_get(state, &ASSIST_REPORT_CUR);
    let start = cur
        .as_ref()
        .and_then(|value| value.get("dayStart"))
        .and_then(serde_json::Value::as_i64);
    if let (Some(cur), Some(start)) = (cur.as_ref(), start) {
        if start < boundary {
            let current_roster;
            let roster = match previous_roster {
                Some(roster) => roster,
                None => {
                    current_roster = assist_report_favor_snapshot(state);
                    &current_roster
                }
            };
            let bucket = serde_json::json!({
                "manufacture": cur.get("manufacture").cloned().unwrap_or_else(|| serde_json::json!({})),
                "trading": cur.get("trading").cloned().unwrap_or_else(|| serde_json::json!({})),
                "favor": assist_report_final_favor(cur, roster),
            });
            let ts = (start + 86_400).to_string();
            let mut path = ASSIST_REPORT_DAYS.to_vec();
            path.push(ts.as_str());
            if dtnext_rules::ext_set(state, &path, bucket).is_err() {
                return None;
            }
        }
    }
    if cur.is_none() || start != Some(boundary) {
        let mut fresh = assist_report_empty();
        fresh["dayStart"] = serde_json::json!(boundary);
        if dtnext_rules::ext_set(state, &ASSIST_REPORT_CUR, fresh).is_err() {
            return None;
        }
    }
    let oldest = boundary - (ASSIST_REPORT_DAY_SPAN - 1) * 86_400;
    for key in dtnext_rules::ext_object_keys(state, &ASSIST_REPORT_DAYS) {
        let Ok(day) = key.parse::<i64>() else {
            continue;
        };
        if day < oldest {
            let mut path = ASSIST_REPORT_DAYS.to_vec();
            path.push(key.as_str());
            if dtnext_rules::ext_remove(state, &path).is_err() {
                return None;
            }
        }
    }
    Some(boundary)
}

/// 给当日 `favor` 补齐缺少观测记录的副手（无变化时 `[v,v]`）。
fn assist_report_final_favor(
    cur: &serde_json::Value,
    roster: &[(i64, f64)],
) -> serde_json::Value {
    let mut favor = cur
        .get("favor")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for &(id, value) in roster {
        let inst = id.to_string();
        favor
            .entry(inst)
            .or_insert_with(|| serde_json::json!({ "before": value, "after": value }));
    }
    serde_json::Value::Object(favor)
}

/// 制造站结算：在当前游戏日按产出物品累加 `count` 与实际生产秒 `time`（多房间逐次累加），
/// 日内只写 `cur`，跨 04:00 后由 `assist_report_advance` 结算成已结束日桶。
pub(super) fn assist_report_add_manufacture(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    count: i64,
    seconds: i64,
) {
    if count <= 0 {
        return;
    }
    if assist_report_advance(state, now, None).is_none() {
        return;
    }
    let path = ["building", "assistReport", "cur", "manufacture", item_id];
    let mut count_total = count;
    let mut time_total = seconds.max(0);
    if let Some(value) = dtnext_rules::ext_get(state, &path) {
        count_total += value
            .get("count")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        time_total += value
            .get("time")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
    }
    let value = serde_json::json!({ "count": count_total, "time": time_total });
    let _ = dtnext_rules::ext_set(state, &path, value);
}

/// 贸易结算：在当前游戏日累加龙门币 `count` 与已完成订单数 `order`（口径同制造）。
pub(super) fn assist_report_add_trading(state: &mut PlayerState, now: i64, gold: i64, orders: i64) {
    if gold <= 0 && orders <= 0 {
        return;
    }
    if assist_report_advance(state, now, None).is_none() {
        return;
    }
    let path = ["building", "assistReport", "cur", "trading", "4001"];
    let mut count_total = gold.max(0);
    let mut order_total = orders.max(0);
    if let Some(value) = dtnext_rules::ext_get(state, &path) {
        count_total += value
            .get("count")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        order_total += value
            .get("order")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
    }
    let value = serde_json::json!({ "count": count_total, "order": order_total });
    let _ = dtnext_rules::ext_set(state, &path, value);
}

/// 三种订单交付入口与 WAL 重放使用同一任务事件投影，每单只计一次。
pub(super) fn advance_delivery_missions(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    items: &[String],
) -> Result<(), RuleError> {
    let Some(package) = package else {
        return Ok(());
    };
    let mut counts = std::collections::BTreeMap::new();
    for item in items {
        *counts.entry(item.as_str()).or_insert(0_i64) += 1;
    }
    for (item, count) in counts {
        dtnext_rules::mission_on_delivery_order(state, package, now, item, count)?;
    }
    Ok(())
}

/// 贸易结算 gains 里的龙门币（4001/GOLD）总量。
pub(super) fn assist_report_gold(gains: &[dtnext_rules::Bundle]) -> i64 {
    gains
        .iter()
        .filter(|bundle| bundle.id == "4001" || bundle.ty == "GOLD")
        .map(|bundle| bundle.count.max(0))
        .sum()
}

fn assist_report_assist_ids(state: &mut PlayerState) -> Vec<i64> {
    state
        .get(&["building", "assist"])
        .and_then(|value| value.as_array().cloned())
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_i64)
                .filter(|id| *id > 0)
                .collect()
        })
        .unwrap_or_default()
}

/// 当前副手（`building.assist` 里 >0 的槽）与其 `favorPoint` 快照，顺序稳定。
///
/// `favorPoint` 在存档里是浮点叶子（`accrue_favor` 用 `leaf_f64` 累加），必须用 `get_f64` 读，
/// 否则日内有一次 `+gain` 后整数读取会失败、报告退化成 0。
pub(super) fn assist_report_favor_snapshot(state: &mut PlayerState) -> Vec<(i64, f64)> {
    let ids = assist_report_assist_ids(state);
    assist_report_favor_for(state, ids)
}

fn assist_report_favor_for(
    state: &mut PlayerState,
    ids: impl IntoIterator<Item = i64>,
) -> Vec<(i64, f64)> {
    ids.into_iter()
        .map(|id| {
            let inst = id.to_string();
            let favor = state
                .get_f64(&["troop", "chars", inst.as_str(), "favorPoint"])
                .unwrap_or(0.0);
            (id, favor)
        })
        .collect()
}

/// 记录副手信赖的当日首次值 / 最近值：`before` 保持当日首次观测，`after` 取当日最大值。
///
/// 无变化也落 `[v,v]`，使已结算桶能列出当日全部副手（与官服 4 桶一致）；仅当袭击值倒退
/// （异常）时跳过。tick 的 WAL 重放会再次以同一 (before, after) 落到同一 `cur`，取值幂等。
pub(super) fn assist_report_record_favor(
    state: &mut PlayerState,
    now: i64,
    before: &[(i64, f64)],
    after: &[(i64, f64)],
) {
    if assist_report_advance(state, now, None).is_none() {
        return;
    }
    assist_report_write_favor(state, before, after);
}

/// 换人后仍用换人前的名单补齐旧日桶，不能把新副手记入昨天。
pub(super) fn assist_report_record_assist_change(
    state: &mut PlayerState,
    now: i64,
    before: &[(i64, f64)],
) {
    if assist_report_advance(state, now, Some(before)).is_none() {
        return;
    }
    let after = assist_report_favor_for(state, before.iter().map(|&(id, _)| id));
    assist_report_write_favor(state, before, &after);
}

fn assist_report_write_favor(
    state: &mut PlayerState,
    before: &[(i64, f64)],
    after: &[(i64, f64)],
) {
    for ((id, before_favor), (_, after_favor)) in before.iter().zip(after.iter()) {
        let inst = id.to_string();
        let path = ["building", "assistReport", "cur", "favor", inst.as_str()];
        let existing = dtnext_rules::ext_get(state, &path);
        let day_before = existing
            .as_ref()
            .and_then(|value| value.get("before"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(*before_favor);
        let day_after = existing
            .as_ref()
            .and_then(|value| value.get("after"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(*before_favor);
        let after_value = after_favor.max(day_after);
        if after_value < day_before {
            continue;
        }
        let value = serde_json::json!({ "before": day_before, "after": after_value });
        let _ = dtnext_rules::ext_set(state, &path, value);
    }
}

fn assist_report_clamp_favor(value: i64, max_favor: i64) -> i64 {
    if max_favor > 0 {
        value.min(max_favor)
    } else {
        value
    }
}

/// 读端：按 04:00 日界起连续 0/-1/-2/-3 天的**已结束**游戏日桶组装 4 个报告；
/// 缺桶的日期返回空对象/空数组（不伪造）。
pub(super) fn assist_report_read(
    state: &mut PlayerState,
    now: i64,
    max_favor: i64,
) -> Vec<serde_json::Value> {
    let boundary = assist_report_advance(state, now, None)
        .unwrap_or_else(|| assist_report_day_boundary(now));
    let current = assist_report_favor_snapshot(state);
    let mut reports = Vec::with_capacity(ASSIST_REPORT_DAY_SPAN as usize);
    for offset in [0i64, -86_400, -172_800, -259_200] {
        let day = boundary + offset;
        let day_key = day.to_string();
        let mut path = ASSIST_REPORT_DAYS.to_vec();
        path.push(day_key.as_str());
        let bucket = dtnext_rules::ext_get(state, &path);
        let manufacture = bucket
            .as_ref()
            .and_then(|value| value.get("manufacture"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let trading = bucket
            .as_ref()
            .and_then(|value| value.get("trading"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let favor = match bucket.as_ref() {
            None => serde_json::json!([]),
            Some(bucket) => {
                let mut list = Vec::with_capacity(current.len());
                for (id, current_favor) in &current {
                    let inst = id.to_string();
                    let entry = bucket
                        .get("favor")
                        .and_then(|value| value.get(inst.as_str()));
                    let (before, after) = match entry {
                        Some(entry) => (
                            entry
                                .get("before")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(*current_favor),
                            entry
                                .get("after")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(*current_favor),
                        ),
                        None => (*current_favor, *current_favor),
                    };
                    list.push(serde_json::json!({
                        "charInstId": id,
                        "favorChange": [
                            assist_report_clamp_favor(before.round() as i64, max_favor),
                            assist_report_clamp_favor(after.round() as i64, max_favor),
                        ],
                    }));
                }
                serde_json::Value::Array(list)
            }
        };
        reports.push(serde_json::json!({
            "ts": day,
            "manufacture": manufacture,
            "trading": trading,
            "favor": favor,
        }));
    }
    reports
}
