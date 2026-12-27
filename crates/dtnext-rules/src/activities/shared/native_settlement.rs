//! Validate display-only extras against authored rewards or the exact activity
//! edition in the drop catalog. The latter must never substitute another rank,
//! a merely similar rerun, or a stochastic sample for a fixed event coin.
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::stage::{COMPLETE_STATE, STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::battle::activity::{DropRound, Drops};
use crate::battle::drop_patterns;
use super::sidestory::battle::{configured_item, first_item, fixed_item, stage_rewards};
use super::window::ActivityPeriod;

fn scoped(stage: &str) -> Option<&str> {
    let (edition, _) = stage.split_once('_')?;
    matches!(edition, "act5d0" | "act21side" | "act24side" | "act25side" | "act29side" | "act38side" |
        "act42side" | "act44side" | "act45side" | "act46side" | "act50side" | "act54side" | "act55side")
        .then_some(edition)
}

fn active_edition(pkg: &Package, original: &str, now: i64) -> Option<String> {
    let rerun = format!("{}sre", original.strip_suffix("side")?);
    [original, rerun.as_str()].into_iter()
        .filter_map(|edition| {
            let activity = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, edition)?;
            let (start, end) = ActivityPeriod::Play.positive_range(activity).map(|range| (*range.start(), *range.end()))?;
            (start <= now && now <= end).then_some((start, edition))
        })
        .max_by_key(|(start, _)| *start)
        .map(|(_, edition)| edition.to_owned())
}

fn edition_alias<'a>(pkg: &'a Package, edition: &str, shown: &'a str) -> &'a str {
    // The shared stage may display the latest rerun item. A replacement is
    // legal only if a unique same-family item is present in ActivityItems.
    let family = |id: &'a str| id.strip_suffix("_rep_1").unwrap_or(id);
    let Some(items) = pkg.list(ACTIVITY_TABLE, "ActivityItems", edition) else { return shown };
    let mut matches = (0..items.len()).filter_map(|i| items.str(i))
        .filter(|id| family(id) == family(shown));
    match (matches.next(), matches.next()) {
        (Some(id), None) => id,
        _ => shown,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot { First, Normal, Special, Additional, Furniture }

#[derive(Clone, Copy)]
struct Check {
    include_first: bool,
    strict_first: bool,
    strict_repeat: bool,
}

fn known(
    pkg: &Package, stage: &str, started_at: i64, rank: i64, check: Check,
) -> RuleResult<Vec<(Slot, RewardBundle)>> {
    let Some(original) = scoped(stage) else { return Ok(vec![]) };
    let Some(info) = stage_rewards(pkg, stage) else { return Ok(vec![]) };
    let Some(rows) = info.list("DisplayDetailRewards") else { return Ok(vec![]) };
    let active = if original == crate::act5d0::ORIGINAL {
        // 喧闹法则复刻改用了 act14d7，常驻别传另有独立的奖励表。
        let Some(id) = crate::act5d0::edition_at(pkg, started_at, false) else { return Ok(vec![]) };
        Some(id.to_owned())
    } else {
        active_edition(pkg, original, started_at)
    };
    let edition = active.as_deref().unwrap_or(original);
    let diamond = pkg.record(STAGE_TABLE, STAGES_CONTAINER, stage)
        .and_then(|row| row.i64("DiamondOnceDrop")).is_some_and(|count| count > 0);
    let mut rows_by_id = std::collections::BTreeMap::new();
    let unavailable = |strict: bool, error: RuleError| -> RuleResult {
        if strict { return Err(error); }
        tracing::debug!(stage, %error, "skipping display-only reward without a proven quantity");
        Ok(())
    };
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else {
            unavailable(check.strict_first || check.strict_repeat, RuleError::internal("原包关卡掉落展示行无效"))?;
            continue;
        };
        let kind = row.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE);
        let is_first = matches!(kind, Some("COMPLETE" | "ONCE"));
        let strict = if is_first { check.strict_first } else { check.strict_repeat };
        if is_first && (!check.include_first || rank != COMPLETE_STATE) { continue; }
        let entry = (|| -> RuleResult<_> {
            let id = row.nonempty_str("Id").or_internal("关卡掉落缺少物品标识")?;
            let ty = row.enum_name("Type", ITEM_TYPE_ENUM).or_internal("关卡掉落缺少物品类型")?;
            let event_item = matches!(ty, "ACTIVITY_COIN" | "ACTIVITY_ITEM");
            if active.is_none() && event_item { return Ok(None); }
            if is_first && id == "4002" && ty == "DIAMOND" && diamond {
                // Standard stage settlement handles the native once-only prime.
                return Ok(None);
            }
            let slot = match kind {
                Some("COMPLETE" | "ONCE") => Slot::First,
                Some("NONE") => return Ok(None),
                Some("NORMAL") => Slot::Normal,
                Some("SPECIAL") => Slot::Special,
                Some("ADDITIONAL" | "CHARM_DROP") => Slot::Additional,
                Some("FUNITURE_DROP") => Slot::Furniture,
                _ => return Err(RuleError::internal(format!("缺少已核实的关卡掉落类型规则：{stage}/{id}"))),
            };
            let id = if event_item { edition_alias(pkg, edition, id) } else { id };
            Ok(Some((id, ty, slot)))
        })();
        let (id, ty, slot) = match entry {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(reason) => { unavailable(strict, reason)?; continue; }
        };
        let initial = Some((slot, ty));
        let record = rows_by_id.entry((is_first, id)).or_insert(initial);
        if *record != initial { *record = None; }
    }
    let mut out = Vec::new();
    for ((is_first, id), record) in rows_by_id {
        let strict = if is_first { check.strict_first } else { check.strict_repeat };
        let Some((slot, ty)) = record else {
            unavailable(strict, RuleError::internal(format!("原包掉落有不同奖励类别，不能合并推断：{stage}/{id}")))?;
            continue;
        };
        let authored = if is_first { first_item(pkg, info, id) } else { fixed_item(pkg, info, rank, id) };
        let reward = authored.or_else(|| {
            if is_first && ty == "CHAR" {
                // 干员不在物品表中，首通类型取自关卡展示行。
                drop_patterns::fixed(pkg, edition, stage, rank, true, id)
                    .map(|count| RewardBundle::new(id, count, ty))
            } else {
                configured_item(pkg, edition, stage, rank, is_first, id)
            }
        });
        if let Some(item) = reward.filter(|r| r.item_type == ty) {
            // An explicit zero is proof of no award, not a synthetic item.
            if item.count > 0 { out.push((slot, item)); }
        } else if !is_first && !matches!(ty, "ACTIVITY_COIN" | "ACTIVITY_ITEM")
            && drop_patterns::covers(pkg, stage, started_at, rank, id)
        {
            // The shared engine owns the whole sampled material bundle.
        } else {
            unavailable(strict, RuleError::internal(format!(
                "缺少已核实的 {rank} 星关卡奖励数量或可结算权重：{edition}/{stage}/{id}"
            )))?;
        }
    }
    Ok(out)
}

pub(crate) fn require_native_settlement(pkg: &Package, stage: &str, started_at: i64, first: bool) -> RuleResult {
    if scoped(stage).is_some() {
        // DisplayDetailRewards 未分评级。二星仅按实际 PassRewards 或二星配置结算。
        known(pkg, stage, started_at, COMPLETE_STATE, Check {
            include_first: first, strict_first: first, strict_repeat: true,
        })?;
    }
    Ok(())
}

pub(crate) fn apply_native_settlement(round: DropRound<'_>, drops: &mut Drops) -> RuleResult {
    if round.rank < 2 { return Ok(()); }
    let paid = round.stage.ap_cost > 0 && round.ap_charged > 0;
    for (slot, item) in known(round.package, &round.stage.stage_id, round.started_at, round.rank, Check {
        // Only the final settlement's first-clear gate issues this vector.
        // A repeat must not start failing because its unused first reward is unknown.
        include_first: true, strict_first: false, strict_repeat: paid && round.rank == COMPLETE_STATE,
    })? {
        let to = match slot {
            Slot::First => &mut drops.first, Slot::Normal => &mut drops.normal, Slot::Special => &mut drops.unusual,
            Slot::Additional => &mut drops.additional, Slot::Furniture => &mut drops.furniture,
        };
        to.retain(|r| r.id != item.id);
        to.push(item);
    }
    Ok(())
}
