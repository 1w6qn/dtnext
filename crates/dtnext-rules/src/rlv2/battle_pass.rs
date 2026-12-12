//! 源流堆栈：开放档位、累计样本和一次性领奖。
use super::*;
use crate::grant::{grant_rewards_with_chars, item_type_name, RewardBundle};

fn milestones<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail
        .list("Milestones")
        .into_iter()
        .flat_map(|rows| (0..rows.len()).filter_map(move |i| rows.table(i)))
}

fn cap(detail: &Record<'_>, now: i64) -> Option<i64> {
    let max = milestones(detail)
        .filter_map(|row| row.i64("TokenNum"))
        .max()?;
    let Some(rows) = detail
        .list("MilestoneUpdates")
        .filter(|rows| !rows.is_empty())
    else {
        return Some(max);
    };
    // 首档内容包用负数哨兵为 UpdateTime；结束时间只是下一档的展示周期边界。
    Some(
        (0..rows.len())
            .filter_map(|i| rows.table(i))
            .filter(|row| row.i64("UpdateTime").unwrap_or(i64::MIN) <= now)
            .filter_map(|row| row.i64("MaxBpCount"))
            .max()
            .unwrap_or(0)
            .min(max),
    )
}

pub(crate) fn sample_cap(pkg: &Package, theme: &str, now: i64) -> Option<i64> {
    if pkg
        .record(RLV2_TABLE, "Topics", theme)
        .and_then(|topic| topic.i64("StartTime"))
        .is_some_and(|start| now < start)
    {
        return Some(0);
    }
    cap(&pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?, now)
}

fn deliver<'a>(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    mut bp: Value,
    rows: impl IntoIterator<Item = Record<'a>>,
) -> Result<Vec<Value>, RuleError> {
    let mut rewards = Vec::new();
    let mut changed = false;
    let mut claimed = bp["reward"].as_object().cloned().unwrap_or_default();
    for row in rows {
        let id = row
            .str("Id")
            .ok_or_else(|| RuleError::internal("里程碑缺少 ID"))?;
        if claimed
            .get(id)
            .is_some_and(|value| value.as_i64() == Some(1) || value.as_bool() == Some(true))
        {
            continue;
        }
        let count = row.i64("ItemCount").unwrap_or(0);
        if count > 0 {
            let item = row
                .str("ItemID")
                .or_else(|| row.str("ItemId"))
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::internal("里程碑缺少奖励物品"))?;
            let kind = item_type_name(pkg, row.i64("ItemType").unwrap_or(0));
            if kind == "NONE" {
                return Err(RuleError::internal("里程碑奖励类型无效"));
            }
            rewards.push(RewardBundle::new(item, count, kind));
        }
        claimed.insert(id.to_owned(), json!(1));
        changed = true;
    }
    let items = grant_rewards_with_chars(state, pkg, now, &rewards)?.reward_items;
    if changed {
        bp["reward"] = json!(claimed);
        state.set_value(&["rlv2", "outer", theme, "bp"], bp)?;
    }
    Ok(items)
}

pub fn claim_samples(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    rewards: &[String],
) -> Result<Vec<Value>, RuleError> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return Ok(Vec::new());
    };
    let Some(bp) = state
        .get(&["rlv2", "outer", theme, "bp"])
        .filter(Value::is_object)
    else {
        return Ok(Vec::new());
    };
    let eligible = bp["point"]
        .as_i64()
        .unwrap_or(0)
        .min(sample_cap(pkg, theme, now).unwrap_or(0));
    let rows: std::collections::BTreeMap<_, _> = milestones(&detail)
        .filter(|row| row.i64("TokenNum").is_some_and(|token| token <= eligible))
        .filter_map(|row| Some((row.str("Id")?, row)))
        .collect();
    let mut candidate = state.fork();
    let items = deliver(
        &mut candidate,
        pkg,
        now,
        theme,
        bp,
        rewards
            .iter()
            .filter_map(|id| rows.get(id.as_str()).copied()),
    )?;
    *state = candidate;
    Ok(items)
}

pub fn purchase_levels(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    target: &str,
    quoted: i64,
) -> Result<Vec<Value>, RuleError> {
    let topic = pkg
        .record(RLV2_TABLE, "Topics", theme)
        .ok_or_else(|| RuleError::bad_request("未知集成战略主题"))?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, theme)
        .ok_or_else(|| RuleError::bad_request("未知集成战略主题"))?;
    let stored = topic
        .i64("FullStoredTime")
        .is_some_and(|start| start > 0 && now >= start);
    let enrolled = detail
        .table("DetailConst")
        .and_then(|constants| constants.str("BpPurchaseActiveEnroll"))
        .filter(|id| !id.is_empty())
        .and_then(|id| scrap::row(&detail, "Enrolls", id))
        .and_then(|row| row.i64("EnrollTime"))
        .is_some_and(|start| now >= start);
    if !(stored || enrolled) {
        return Err(RuleError::bad_request("主题尚未开放购买等级"));
    }
    let mut bp = state
        .get(&["rlv2", "outer", theme, "bp"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"point":0,"reward":{}}));
    let point = bp["point"].as_i64().unwrap_or(0);
    let rows: Vec<_> = milestones(&detail).collect();
    let active_cap = cap(&detail, now).unwrap_or(0);
    let (level, base) = rows
        .iter()
        .filter_map(|row| Some((row.i64("Level")?, row.i64("TokenNum")?)))
        .filter(|(_, token)| *token <= point)
        .max()
        .unwrap_or((0, 0));
    let row = rows
        .iter()
        .find(|row| row.str("Id") == Some(target))
        .ok_or_else(|| RuleError::bad_request("无效的目标等级"))?;
    let wanted = row.i64("Level").unwrap_or(0);
    let threshold = row
        .i64("TokenNum")
        .filter(|&n| n > base || wanted <= level)
        .ok_or_else(|| RuleError::internal("里程碑缺少有效积分阈值"))?;
    if wanted <= level {
        return Ok(Vec::new());
    }
    let cost = wanted - level;
    if quoted != cost || threshold > active_cap {
        return Err(RuleError::bad_request("购买价格或开放等级已变化"));
    }
    let diamond = state.get_i64(&["status", "androidDiamond"]).unwrap_or(0);
    if diamond < cost {
        return Err(RuleError::bad_request("至纯源石不足"));
    }
    let point = point.saturating_add(threshold - base).min(active_cap);
    bp["point"] = json!(point);
    let mut candidate = state.fork();
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
        .debit(&mut candidate, Some((pkg, now)), "至纯源石", cost)?;
    let items = deliver(
        &mut candidate,
        pkg,
        now,
        theme,
        bp,
        rows.into_iter()
            .filter(|row| row.i64("Level").is_some_and(|n| n > level && n <= wanted)),
    )?;
    *state = candidate;
    Ok(items)
}
