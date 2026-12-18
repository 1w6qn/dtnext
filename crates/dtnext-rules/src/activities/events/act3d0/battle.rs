use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::RETRO_TABLE;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use dtnext_rules_core::stage::{StageDropEntry, StandardBattleStage};
use crate::{GrantedItem, RuleError};

use super::{ORIGINAL, ORIGINAL_FAVOR, RERUN};

const PERMANENT: &str = "permanent_sidestory_2_Heart_Of_Surging_Flame";
const RERUN_STORY: &str = "act11d7_st01";
const ORIGINAL_F4_OPEN: i64 = 1_567_059_000;
pub(crate) const ORIGINAL_EX_OPEN: i64 = 1_567_454_400;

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

/// 开战时固定费用与活动版本。战报和 WAL 重放均凭此选择关卡版本。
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
        BattleEdition::Original => match stage_id {
            RERUN_STORY => false,
            "a003_f04" => now >= ORIGINAL_F4_OPEN,
            id if id.starts_with("a003_ex") => now >= ORIGINAL_EX_OPEN,
            _ => true,
        },
        BattleEdition::Rerun => package
            .record(STAGE_TABLE, "StageValidInfo", stage_id)
            .and_then(|row| row.i64("StartTs"))
            .is_none_or(|start| now >= start),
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
    now: i64,
) -> BattleEntry {
    stage
        .first_rewards
        .retain(|reward| !is_currency(&reward.id));
    stage
        .drop_entries
        .retain(|StageDropEntry { item_id, .. }| !is_currency(item_id));
    if edition == BattleEdition::Original {
        if let Some(ap) = original_main_ap(&stage.stage_id) {
            stage.ap_cost = ap;
            stage.ap_fail_return = ap - 1;
            stage.exp_gain = ap * 10;
            stage.gold_gain = ap * 10;
            stage.pass_favor = ap - 1;
            stage.complete_favor = ap;
        }
        if let Some(suffix) = stage.zone_id.strip_prefix("act11d7_") {
            stage.zone_id = format!("A003_{suffix}");
        }
    }
    let mut ticket_cost = if edition.activity_id().is_some() && record.str("EtItemId").is_some() {
        record.i64("EtCost").unwrap_or_default().max(0)
    } else {
        0
    };
    let mut ticket_fail_return = record
        .i64("EtFailReturn")
        .unwrap_or_default()
        .clamp(0, ticket_cost);
    if edition == BattleEdition::Original && now < ORIGINAL_F4_OPEN {
        if let Some(cost) = match stage.stage_id.as_str() {
            "a003_f01" => Some(4),
            "a003_f02" => Some(6),
            "a003_f03" => Some(8),
            _ => None,
        } {
            ticket_cost = cost;
            ticket_fail_return = cost - 1;
        }
    }
    BattleEntry {
        edition,
        ticket_cost,
        ticket_fail_return,
    }
}

fn original_main_ap(stage_id: &str) -> Option<i64> {
    let index = stage_id.strip_prefix("a003_")?.parse::<usize>().ok()?;
    [8, 12, 16, 16, 16, 20, 20, 20]
        .get(index.checked_sub(1)?)
        .copied()
}

fn is_currency(id: &str) -> bool {
    id.starts_with("et_ObsidianPass") || id.starts_with("token_Obsidian")
}

pub(crate) fn can_pay(state: &mut PlayerState, entry: &BattleEntry) -> bool {
    entry.edition.activity_id().is_none_or(|activity_id| {
        entry.ticket_cost == 0 || super::ticket(state, activity_id) >= entry.ticket_cost
    })
}

pub(crate) fn pay(state: &mut PlayerState, entry: &BattleEntry) -> Result<(), RuleError> {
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
) -> Result<Option<GrantedItem>, RuleError> {
    let Some(activity_id) = entry.edition.activity_id() else {
        return Ok(None);
    };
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

/// 客户端掉落表只有展示稀有度。两期活动的具体三星数量由当期兑换资料补足。
pub(crate) fn add_drops(
    edition: BattleEdition,
    stage_id: &str,
    victory_state: i64,
    started_at: i64,
    wobble: i64,
    first: &mut Vec<RewardBundle>,
    special: &mut Vec<RewardBundle>,
) {
    let Some(items) = edition.items() else {
        return;
    };
    if victory_state != 3 {
        return;
    }
    let add = |out: &mut Vec<RewardBundle>, id: &str, count, ty| {
        if count > 0 {
            out.push(RewardBundle::new(id, count, ty));
        }
    };
    let stage = stage_id.strip_prefix("a003_").unwrap_or_default();
    let index = |id: &str| id.parse::<usize>().ok()?.checked_sub(1);
    if let Some(index) = index(stage) {
        let quantities = if edition == BattleEdition::Original {
            [
                (2, 8),
                (3, 12),
                (4, 16),
                (0, 32),
                (8, 0),
                (5, 20),
                (0, 40),
                (10, 0),
            ]
        } else {
            [
                (3, 12),
                (4, 16),
                (6, 24),
                (0, 48),
                (12, 0),
                (7, 28),
                (0, 60),
                (15, 0),
            ]
        };
        if let Some(&(ticket, obsidian)) = quantities.get(index) {
            add(special, items.ticket, ticket, "ET_STAGE");
            add(special, items.obsidian, obsidian, "ACTIVITY_ITEM");
        }
    } else if let Some(index) = stage.strip_prefix('f').and_then(index) {
        if let Some(&(initial, adjusted)) = [(20, 18), (20, 35), (20, 60), (30, 80)].get(index) {
            // 8 月 29 日按比例调整门票和产出。更新前 F1/F2 的均值按倍率回推。
            let repeat = if edition == BattleEdition::Original && started_at < ORIGINAL_F4_OPEN {
                [12, 21, 32, 80][index]
            } else {
                adjusted
            };
            add(first, items.coin, initial, "ACTIVITY_ITEM");
            add(special, items.coin, repeat + wobble, "ACTIVITY_ITEM");
        }
    } else if let Some(stage) = stage.strip_prefix("ex") {
        let (stage, hard) = stage
            .strip_suffix("#f#")
            .map_or((stage, false), |id| (id, true));
        if let Some(&(ticket, coin)) = index(stage)
            .and_then(|index| [(8, 20), (8, 30), (12, 30), (12, 30), (15, 40), (15, 0)].get(index))
        {
            if hard {
                add(first, items.coin, coin, "ACTIVITY_ITEM");
            } else {
                add(first, items.ticket, ticket, "ET_STAGE");
            }
        }
    }
}

pub(crate) fn favor_boost(
    package: &Package,
    edition: BattleEdition,
    started_at: i64,
    char_id: &str,
) -> bool {
    match edition {
        BattleEdition::Original => ORIGINAL_FAVOR.contains(&char_id),
        BattleEdition::Rerun => super::content::detail(package, RERUN).is_some_and(|detail| {
            super::content::dict(detail, "FavorUpList").any(|(key, row)| {
                key == char_id
                    && row
                        .i64("DisplayStartTime")
                        .is_none_or(|start| started_at >= start)
                    && row
                        .i64("DisplayEndTime")
                        .is_none_or(|end| started_at <= end)
            })
        }),
        BattleEdition::Permanent => false,
    }
}
