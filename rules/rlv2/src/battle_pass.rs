use dtnext_rules_core::prelude::*;
use super::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;

#[derive(Clone, Copy)]
struct Milestone<'a> {
    row: Record<'a>,
    id: &'a str,
    level: i64,
    threshold: i64,
}

fn milestones<'a>(detail: &Record<'a>) -> Option<Vec<Milestone<'a>>> {
    let rows = detail.list("Milestones")?;
    (0..rows.len()).map(|i| {
        let row = rows.table(i)?;
        Some(Milestone {
            row,
            id: row.nonempty_str("Id")?,
            level: row.i64("Level")?,
            threshold: row.i64("TokenNum")?,
        })
    }).collect()
}

fn cap(detail: &Record<'_>, rows: &[Milestone<'_>], now: i64) -> Option<i64> {
    let max = rows.iter().map(|row| row.threshold).max()?;
    let updates = detail.list("MilestoneUpdates")?;
    if updates.is_empty() {
        return Some(max);
    }
    // 首档以负数标记立即开放，结束时间只是下一档的展示周期边界。
    let mut available = 0;
    for i in 0..updates.len() {
        let row = updates.table(i)?;
        if row.i64("UpdateTime")? <= now {
            available = available.max(row.i64("MaxBpCount")?);
        }
    }
    Some(available.min(max))
}

pub fn sample_cap(pkg: &Package, theme: &str, now: i64) -> Option<i64> {
    if now < pkg.rogue_topic(theme)?.i64("StartTime")? {
        return Some(0);
    }
    let detail = pkg.rogue_detail(theme)?;
    cap(&detail, &milestones(&detail)?, now)
}

fn deliver<'a>(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    mut bp: Value,
    rows: impl IntoIterator<Item = Milestone<'a>>,
) -> RuleResult<Vec<Value>> {
    let mut rewards = Vec::new();
    let mut changed = false;
    let mut claimed = bp["reward"].as_object().cloned().unwrap_or_default();
    for Milestone { row, id, .. } in rows {
        if claimed
            .get(id)
            .is_some_and(|value| value.as_i64() == Some(1) || value.as_bool() == Some(true))
        {
            continue;
        }
        let count = row.require_i64("ItemCount")?;
        if count > 0 {
            let item = row.nonempty_str("ItemID").or_internal("里程碑缺少奖励物品")?;
            let kind = row.require_enum("ItemType", ITEM_TYPE_ENUM)?;
            RuleError::internal_if(kind == "NONE", "里程碑奖励类型无效")?;
            rewards.push(RewardBundle::new(item, count, kind));
        }
        claimed.insert(id.to_owned(), json!(1));
        changed = true;
    }
    let items = (pkg.services.grant)(state, pkg, now, &rewards)?.reward_items;
    if changed {
        bp["reward"] = json!(claimed);
        state.set_value(&["rlv2", "outer", theme, "bp"], bp)?;
    }
    Ok(items)
}

pub fn claim_samples(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    rewards: &[String],
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(theme).or_bad_request("未知集成战略主题")?;
    let bp = some_or!(state.get(&["rlv2", "outer", theme, "bp"]).filter(Value::is_object), return Ok(Vec::new()));
    let rows = milestones(&detail).or_internal("里程碑配置无效")?;
    let start = pkg.rogue_topic(theme).or_internal("缺少集成战略主题")?.require_i64("StartTime")?;
    let limit = if now < start { 0 } else { cap(&detail, &rows, now).or_internal("里程碑上限配置无效")? };
    let eligible = bp["point"].i64_or_zero().min(limit);
    let rows: std::collections::BTreeMap<_, _> = rows.into_iter()
        .filter(|row| row.threshold <= eligible)
        .map(|row| (row.id, row))
        .collect();
    state.try_update(|candidate| {
        let items = deliver(
            candidate,
            pkg,
            now,
            theme,
            bp,
            rewards
                .iter()
                .filter_map(|id| rows.get(id.as_str()).copied()),
        )?;
        Ok(items)
    })
}

pub fn purchase_levels(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    target: &str,
    quoted: i64,
) -> RuleResult<Vec<Value>> {
    let topic = pkg.rogue_topic(theme).or_bad_request("未知集成战略主题")?;
    let detail = pkg.rogue_detail(theme).or_bad_request("未知集成战略主题")?;
    let start = topic.require_i64("FullStoredTime")?;
    let stored = start > 0 && now >= start;
    let enrolled = detail
        .table("DetailConst")
        .and_then(|constants| constants.str("BpPurchaseActiveEnroll"))
        .filter(|id| !id.is_empty())
        .and_then(|id| detail.dict_record("Enrolls", id))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| now >= start);
    RuleError::reject_if(!(stored || enrolled), "主题尚未开放购买等级")?;
    let mut bp = state
        .get(&["rlv2", "outer", theme, "bp"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"point":0,"reward":{}}));
    let point = bp["point"].i64_or_zero();
    let rows = milestones(&detail).or_internal("里程碑配置无效")?;
    let active_cap = cap(&detail, &rows, now).or_internal("里程碑上限配置无效")?;
    let (level, base) = rows.iter().filter(|row| row.threshold <= point)
        .map(|row| (row.level, row.threshold)).max().unwrap_or((0, 0));
    let row = rows.iter().find(|row| row.id == target).or_bad_request("无效的目标等级")?;
    let (wanted, threshold) = (row.level, row.threshold);
    RuleError::internal_if(wanted > level && threshold <= base, "里程碑缺少有效积分阈值")?;
    if wanted <= level {
        return Ok(Vec::new());
    }
    let cost = wanted - level;
    RuleError::reject_if(quoted != cost || threshold > active_cap, "购买价格或开放等级已变化")?;
    let diamond = state.get_i64_or_zero(&["status", "androidDiamond"]);
    RuleError::reject_if(diamond < cost, "至纯源石不足")?;
    let point = point.saturating_add(threshold - base).min(active_cap);
    bp["point"] = json!(point);
    state.try_update(|candidate| {
        (pkg.services.spend_diamonds)(candidate, pkg, now, cost)?;
        let items = deliver(
            candidate,
            pkg,
            now,
            theme,
            bp,
            rows.into_iter()
                .filter(|row| row.level > level && row.level <= wanted),
        )?;
        Ok(items)
    })
}
