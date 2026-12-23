use super::*;
use dtnext_data::record::key_values;
use dtnext_rules_core::reward::item_type_name;
use std::collections::BTreeSet;

pub(in super::super) fn developments<'a>(p: &'a Package, t: &str) -> RuleResult<Record<'a>> {
    let n = t.strip_prefix("rogue_").or_bad_request("主题编号无效")?;
    let config = root(p)?
        .table("CustomizeData")
        .and_then(|v| v.table(&format!("Rl0{n}")))
        .or_internal("缺少主题养成表")?;
    if matches!(t, "rogue_1" | "rogue_2" | "rogue_3") {
        Ok(config)
    } else {
        config.table("CommonDevelopment").or_internal("缺少天赋树")
    }
}
pub fn unlock_buff(
    s: &mut PlayerState,
    p: &Package,
    t: &str,
    id: &str,
    now: i64,
) -> RuleResult<bool> {
    RuleError::reject_if(topic(p, t)?.i64_or_zero("StartTime") > now, "主题尚未开放")?;
    let d = detail(p, t)?;
    let tree = developments(p, t)?;
    let row = tree
        .dict_record("Developments", id)
        .or_bad_request("天赋不存在")?;
    RuleError::reject_if(!enroll(d, row, now), "天赋尚未开放")?;
    let mut buff = s
        .get(&["rlv2", "outer", t, "buff"])
        .or_bad_request("主题尚未初始化")?;
    let unlocked = |id: &str| buff["unlocked"][id].i64_or_zero() > 0;
    if unlocked(id) {
        return Ok(false);
    }
    let all = d
        .table("DetailConst")
        .and_then(|v| v.bool("NeedAllFrontNode"))
        .unwrap_or(false);
    let pre: Vec<_> = strings(row.list("FrontNodeId")).collect();
    RuleError::reject_if(
        !pre.is_empty()
            && if all {
                !pre.iter().all(|k| unlocked(k))
            } else {
                !pre.iter().any(|k| unlocked(k))
            },
        "缺少前置天赋",
    )?;
    let cost = row.i64_or_zero("TokenCost");
    let total = buff["pointCost"].i64_or_zero() + cost;
    RuleError::reject_if(total > buff["pointOwned"].i64_or_zero(), "可用成长点不足")?;
    buff["pointCost"] = json!(total);
    buff["unlocked"][id] = json!(1);
    s.set_value(&["rlv2", "outer", t, "buff"], buff)?;
    if let Some(name) = row.nonempty_str("BuffName") {
        for (band, _) in key_values(d.list("BandRef"))
            .chain(strings(normal(d)?.list("InitialBandRelic")).map(|key| (key, row)))
        {
            if d.dict_record("Items", band)
                .and_then(|r| r.nonempty_str("UnlockCondDesc"))
                .is_some_and(|text| text.contains(name))
            {
                s.set_i64(&["rlv2", "outer", t, "collect", "band", band, "state"], 1)?;
            }
        }
    }
    Ok(true)
}
pub fn sample_cap(p: &Package, t: &str, now: i64) -> Option<i64> {
    if topic(p, t).ok()?.i64("StartTime")? > now {
        return None;
    }
    detail(p, t)
        .ok()?
        .records("MilestoneUpdates")
        .filter(|r| r.i64_or_zero("UpdateTime") <= now)
        .filter_map(|r| r.i64("MaxBpCount"))
        .max()
}
pub fn claim_samples(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    t: &str,
    ids: &[String],
) -> RuleResult<Vec<Value>> {
    let d = detail(c, t)?;
    let cap = sample_cap(c, t, now).or_bad_request("里程碑未开放")?;
    let available = s
        .get_i64_or_zero(&["rlv2", "outer", t, "bp", "point"])
        .min(cap);
    let mut requested = ids.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let mut rewards = Vec::new();
    let mut marks = Vec::new();
    for row in d.records("Milestones") {
        let Some(id) = row.nonempty_str("Id").filter(|id| requested.remove(id)) else {
            continue;
        };
        if s.get(&["rlv2", "outer", t, "bp", "reward", id])
            .is_some_and(|v| v == 1 || v == true)
        {
            continue;
        }
        RuleError::reject_if(
            row.i64("TokenNum").or_internal("缺少里程碑门槛")? > available,
            "当前里程碑尚未达成",
        )?;
        let item = row
            .nonempty_str("ItemID")
            .or_internal("里程碑奖励缺少物品")?;
        let count = row
            .i64("ItemCount")
            .filter(|v| *v > 0)
            .or_internal("里程碑奖励数量无效")?;
        let ty = item_type_name(c, row.i64("ItemType").or_internal("里程碑奖励类型缺失")?);
        rewards.push(RewardBundle::new(item, count, ty));
        marks.push(id);
    }
    RuleError::reject_if(!requested.is_empty(), "里程碑不存在")?;
    if rewards.is_empty() {
        return Ok(vec![]);
    }
    let outcome = (c.services.grant)(s, c, now, &rewards)?;
    for id in marks {
        s.set_i64(&["rlv2", "outer", t, "bp", "reward", id], 1)?;
    }
    Ok(outcome.reward_items)
}
pub fn purchase_levels(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    t: &str,
    id: &str,
    cost: i64,
) -> RuleResult<Vec<Value>> {
    let d = detail(c, t)?;
    let open = match d
        .table("DetailConst")
        .and_then(|r| r.str("BpPurchaseActiveEnroll"))
    {
        Some("") => root(c)?
            .table("Constant")
            .and_then(|v| v.i64("BpPurchaseSystemUnlockTime")),
        Some(enroll) => d
            .dict_record("Enrolls", enroll)
            .and_then(|v| v.i64("EnrollTime")),
        None => topic(c, t)?.i64("FullStoredTime"),
    }
    .or_internal("缺少等级购买开放时间")?;
    RuleError::reject_if(now < open, "尚未开放等级购买")?;
    let cap = sample_cap(c, t, now).or_bad_request("里程碑未开放")?;
    let path = ["rlv2", "outer", t, "bp", "point"];
    let before = s.get_i64_or_zero(&path);
    let target = d
        .records("Milestones")
        .find(|r| r.str("Id") == Some(id))
        .and_then(|r| r.i64("TokenNum"))
        .or_bad_request("目标等级不存在")?;
    RuleError::reject_if(target <= before || target > cap, "目标等级不可购买")?;
    let mut from = 0;
    let mut ids = vec![];
    for row in d.records("Milestones") {
        let n = row.i64_or_zero("TokenNum");
        if n <= before {
            from = from.max(n)
        } else if n <= target {
            ids.push(
                row.nonempty_str("Id")
                    .or_internal("缺少等级编号")?
                    .to_owned(),
            )
        }
    }
    RuleError::reject_if(cost != ids.len() as i64, "等级购买费用不符")?;
    (c.services.spend_diamonds)(s, c, now, cost)?;
    s.set_i64(&path, (before + target - from).min(cap))?;
    claim_samples(s, c, now, t, &ids)
}
