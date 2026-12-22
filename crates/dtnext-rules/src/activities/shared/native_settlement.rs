//! The original tables omit server-only reward vectors in some editions. Never
//! replace a displayed reward with a guessed quantity or spend AP to obtain it.
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::stage::COMPLETE_STATE;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::battle::activity::{DropRound, Drops};
use super::sidestory::battle::{first_item, fixed_item, stage_rewards};

fn scoped(stage: &str) -> Option<&str> {
    let (edition, _) = stage.split_once('_')?;
    matches!(edition, "act21side" | "act24side" | "act25side" | "act29side" | "act38side" |
        "act42side" | "act44side" | "act45side" | "act46side" | "act50side" | "act54side" | "act55side")
        .then_some(edition)
}

fn currency_open(pkg: &Package, edition: &str, now: i64) -> bool {
    let rerun = format!("{}sre", edition.strip_suffix("side").unwrap_or(edition));
    let open = [edition, rerun.as_str()].into_iter().any(|id| {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id).is_some_and(|r|
            r.i64("StartTime").zip(r.i64("EndTime")).is_some_and(|(start, end)| start <= now && now < end))
    });
    open
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot { First, Normal, Special, Additional, Furniture }

fn known(
    pkg: &Package, stage: &str, started_at: i64, rank: i64, first: bool, strict: bool,
) -> RuleResult<Vec<(Slot, RewardBundle)>> {
    let Some(edition) = scoped(stage) else { return Ok(vec![]) };
    let Some(info) = stage_rewards(pkg, stage) else { return Ok(vec![]) };
    let Some(rows) = info.list("DisplayDetailRewards") else { return Ok(vec![]) };
    let in_event = currency_open(pkg, edition, started_at);
    let mut rows_by_id = std::collections::BTreeMap::new();
    let unavailable = |error: RuleError| -> RuleResult {
        if strict { return Err(error); }
        tracing::debug!(stage, %error, "free stage: skipping original reward without a proven quantity");
        Ok(())
    };
    for i in 0..rows.len() {
        let entry = (|| -> RuleResult<_> {
            let row = rows.table(i).or_internal("原包的关卡掉落展示行无效")?;
            let id = row.nonempty_str("Id").or_internal("关卡掉落缺少物品标识")?;
            let ty = row.i64("Type").and_then(|v| pkg.enum_name(ITEM_TYPE_ENUM, v)).or_internal("关卡掉落缺少物品类型")?;
            if !in_event && matches!(ty, "ACTIVITY_COIN" | "ACTIVITY_ITEM") { return Ok(None); }
            let kind = pkg.enum_name("enum__Torappu_StageDropType", row.i64_or_zero("DropType"));
            let slot = match kind {
                Some("COMPLETE" | "ONCE") if first => Slot::First,
                Some("COMPLETE" | "ONCE" | "NONE") => return Ok(None),
                Some("NORMAL") => Slot::Normal,
                Some("SPECIAL") => Slot::Special,
                Some("ADDITIONAL" | "CHARM_DROP") => Slot::Additional,
                Some("FUNITURE_DROP") => Slot::Furniture,
                _ => return Err(RuleError::internal(format!("原包缺少该掉落类型的实际结算规则：{stage}/{id}"))),
            };
            Ok(Some((id, ty, slot)))
        })();
        let (id, ty, slot) = match entry {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(reason) => { unavailable(reason)?; continue; }
        };
        let initial = Some((slot, ty));
        let record = rows_by_id.entry((slot == Slot::First, id)).or_insert(initial);
        if *record != initial { *record = None; }
    }
    let mut out = Vec::new();
    for ((_, id), record) in rows_by_id {
        let Some((slot, ty)) = record else {
            unavailable(RuleError::internal(format!("原包掉落有不同奖励类别，不能合并推断：{stage}/{id}")))?;
            continue;
        };
        let result = if slot == Slot::First { first_item(pkg, info, id) } else { fixed_item(pkg, info, rank, id) };
        if let Some(item) = result.filter(|r| r.item_type == ty) {
            out.push((slot, item));
        } else {
            unavailable(RuleError::internal(format!("原包缺少 {rank} 星关卡奖励的实际数量或可结算权重：{stage}/{id}")))?;
        }
    }
    Ok(out)
}

pub(crate) fn require_native_settlement(pkg: &Package, stage: &str, started_at: i64, first: bool) -> RuleResult {
    if scoped(stage).is_some() {
        for rank in [2, COMPLETE_STATE] { known(pkg, stage, started_at, rank, first, true)?; }
    }
    Ok(())
}

pub(crate) fn apply_native_settlement(round: DropRound<'_>, drops: &mut Drops) -> RuleResult {
    if round.rank < 2 { return Ok(()); }
    let paid = round.stage.ap_cost > 0 && round.ap_charged > 0;
    for (slot, item) in known(round.package, &round.stage.stage_id, round.started_at, round.rank, false, paid)? {
        // Exact first-pass bundles are already applied by the standard resolver.
        let to = match slot {
            Slot::First => continue, Slot::Normal => &mut drops.normal, Slot::Special => &mut drops.unusual,
            Slot::Additional => &mut drops.additional, Slot::Furniture => &mut drops.furniture,
        };
        to.retain(|r| r.id != item.id);
        to.push(item);
    }
    Ok(())
}
