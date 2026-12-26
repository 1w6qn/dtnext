use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::RETRO_TABLE;
use serde::{Deserialize, Serialize};
use dtnext_rules_core::stage::{StageDropEntry, StandardBattleStage};
use super::{ORIGINAL, RERUN};

const PERMANENT: &str = "permanent_sidestory_2_Heart_Of_Surging_Flame";
const RERUN_STORY: &str = "act11d7_st01";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum BattleEdition {
    Original,
    Rerun,
    Permanent,
}

impl BattleEdition {
    pub(crate) fn activity_id(self) -> Option<&'static str> {
        match self {
            Self::Original => Some(ORIGINAL),
            Self::Rerun => Some(RERUN),
            Self::Permanent => None,
        }
    }

    fn items(self) -> Option<ActivityItems> {
        match self {
            Self::Original => Some(ActivityItems {
                ticket: "et_ObsidianPass",
                obsidian: "token_Obsidian",
                coin: "token_ObsidianCoin",
            }),
            Self::Rerun => Some(ActivityItems {
                ticket: "et_ObsidianPass_rep_1",
                obsidian: "token_Obsidian_rep_1",
                coin: "token_ObsidianCoin_rep_1",
            }),
            Self::Permanent => None,
        }
    }
}

struct ActivityItems {
    ticket: &'static str,
    obsidian: &'static str,
    coin: &'static str,
}

// 费用和活动版本以开战时为准，跨期结算不能重选关卡。
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BattleEntry {
    pub edition: BattleEdition,
    pub ticket_cost: i64,
    pub ticket_fail_return: i64,
}

pub(crate) fn is_stage(stage_id: &str) -> bool {
    stage_id.starts_with("a003_") || stage_id == RERUN_STORY
}

pub(crate) fn edition_at(package: &Package, now: i64, stage_id: &str) -> Option<BattleEdition> {
    if !is_stage(stage_id) {
        return None;
    }
    Some(match super::active_id(package, now) {
        Some(ORIGINAL) => BattleEdition::Original,
        Some(RERUN) => BattleEdition::Rerun,
        _ => BattleEdition::Permanent,
    })
}

pub(crate) fn stage_record<'a>(
    package: &'a Package,
    stage_id: &str,
    edition: BattleEdition,
) -> Option<Record<'a>> {
    match edition {
        BattleEdition::Original if stage_id == RERUN_STORY => None,
        BattleEdition::Original | BattleEdition::Rerun => {
            package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
        }
        BattleEdition::Permanent => package.record(RETRO_TABLE, "StageList", stage_id),
    }
}

pub(crate) fn available(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    edition: BattleEdition,
) -> bool {
    if edition.activity_id().is_some() && !super::accessible(state) {
        return false;
    }
    match edition {
        BattleEdition::Original | BattleEdition::Rerun => {
            let Some(record) = stage_record(package, stage_id, edition) else { return false };
            let Some(items) = edition.items() else { return false };
            if record.i64("EtCost").is_some_and(|cost| cost > 0)
                && record.str("EtItemId") != Some(items.ticket)
            {
                return false;
            }
            let timing = package.record(STAGE_TABLE, "StageValidInfo", stage_id);
            let schedule = timing.and_then(|row| row.i64("StartTs").zip(row.i64("EndTs")));
            if timing.is_some() || edition == BattleEdition::Original {
                // 首开必须有属于该时间段的原生关卡，不能播放复刻配置。
                return schedule.is_some_and(|(start, end)| (start..=end).contains(&now));
            }
            true
        }
        BattleEdition::Permanent => {
            let start = package
                .record(RETRO_TABLE, "StageValidInfo", stage_id)
                .and_then(|row| row.i64("StartTs"));
            start.is_some_and(|start| now >= start)
                && state
                    .get(&["retro", "block", PERMANENT, "open"])
                    .is_some_and(|flag| flag.as_bool() == Some(true) || flag.as_i64() == Some(1))
        }
    }
}

pub(crate) fn configure(
    stage: &mut StandardBattleStage,
    record: &Record<'_>,
    edition: BattleEdition,
    _now: i64,
) -> Option<BattleEntry> {
    let items = edition.items();
    let allowed = |id: &str| !is_currency(id)
        || items.as_ref().is_some_and(|items| [items.ticket, items.obsidian, items.coin].contains(&id));
    stage.first_rewards.retain(|reward| allowed(&reward.id));
    stage.drop_entries.retain(|StageDropEntry { item_id, .. }| allowed(item_id));

    let ticket_cost = if items.as_ref().is_some_and(|items| record.str("EtItemId") == Some(items.ticket)) {
        record.i64("EtCost")?.max(0)
    } else {
        0
    };
    let ticket_fail_return = record.i64("EtFailReturn")?.clamp(0, ticket_cost);
    Some(BattleEntry {
        edition,
        ticket_cost,
        ticket_fail_return,
    })
}

fn is_currency(id: &str) -> bool {
    id.starts_with("et_ObsidianPass") || id.starts_with("token_Obsidian")
}

pub(crate) fn can_pay(state: &mut PlayerState, entry: &BattleEntry) -> bool {
    entry.edition.activity_id().is_none_or(|activity_id| {
        entry.ticket_cost == 0 || super::ticket(state, activity_id) >= entry.ticket_cost
    })
}

pub(crate) fn pay(state: &mut PlayerState, entry: &BattleEntry) -> RuleResult {
    if let Some(id) = entry
        .edition
        .activity_id()
        .filter(|_| entry.ticket_cost > 0)
    {
        super::add_ticket(state, id, -entry.ticket_cost)?;
    }
    Ok(())
}

pub(crate) fn refund_tickets(
    state: &mut PlayerState,
    entry: &BattleEntry,
    refund: i64,
) -> RuleResult<Option<GrantedItem>> {
    let activity_id = some_or!(entry.edition.activity_id(), return Ok(None));
    let refund = refund.clamp(0, entry.ticket_cost);
    if refund == 0 {
        return Ok(None);
    }
    super::add_ticket(state, activity_id, refund)?;
    Ok(entry.edition.items().map(|items| GrantedItem {
        id: items.ticket.to_string(),
        count: refund,
        ty: "ET_STAGE".to_string(),
    }))
}

pub(crate) fn authored_repeat_drops(
    package: &Package,
    edition: BattleEdition,
    stage_id: &str,
    rank: i64,
    special: &mut Vec<RewardBundle>,
) {
    use crate::activities::shared::sidestory::battle::fixed_item;
    let Some(items) = edition.items() else { return };
    let Some(info) = stage_record(package, stage_id, edition)
        .and_then(|record| record.table("StageDropInfo")) else { return };
    special.extend([items.ticket, items.obsidian, items.coin].into_iter()
        .filter_map(|id| fixed_item(package, info, rank, id)));
}

pub(crate) fn favor_boost(
    package: &Package,
    edition: BattleEdition,
    started_at: i64,
    char_id: &str,
) -> bool {
    match edition {
        BattleEdition::Original | BattleEdition::Rerun => edition.activity_id()
            .and_then(|id| super::content::detail(package, id)).is_some_and(|detail| {
            super::content::dict(detail, "FavorUpList").any(|(key, row)| {
                key == char_id
                    && row
                        .i64("DisplayStartTime")
                        .is_some_and(|start| started_at >= start)
                    && row
                        .i64("DisplayEndTime")
                        .is_some_and(|end| started_at <= end)
            })
        }),
        BattleEdition::Permanent => false,
    }
}
