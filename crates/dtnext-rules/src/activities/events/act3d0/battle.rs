use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::RETRO_TABLE;
use serde::{Deserialize, Serialize};
use dtnext_rules_core::stage::{NativeDropGroups, StandardBattleStage};
use super::{ORIGINAL, RERUN};

const PERMANENT: &str = "permanent_sidestory_2_Heart_Of_Surging_Flame";
const RERUN_STORY: &str = "act11d7_st01";
// 2019-08-29 闪断更新后提前开放 OF-F4，并同步上调 OF-F1～3 的门票和产出。
const CARNIVAL_UPDATE: i64 = 1_567_059_000;
const EX_OPEN: i64 = 1_567_454_400;

pub(super) fn original_open(stage_id: &str, now: i64) -> bool {
    match stage_id {
        "a003_f04" => now >= CARNIVAL_UPDATE,
        id if id.starts_with("a003_ex") => now >= EX_OPEN,
        id => id.starts_with("a003_"),
    }
}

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
        BattleEdition::Original => original_open(stage_id, now),
        BattleEdition::Rerun => {
            let Some(record) = stage_record(package, stage_id, edition) else { return false };
            let Some(items) = edition.items() else { return false };
            if record.i64("EtCost").is_some_and(|cost| cost > 0)
                && record.str("EtItemId") != Some(items.ticket)
            {
                return false;
            }
            let timing = package.record(STAGE_TABLE, "StageValidInfo", stage_id);
            let schedule = timing.and_then(|row| row.i64("StartTs").zip(row.i64("EndTs")));
            if timing.is_some() {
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
    now: i64,
) -> Option<BattleEntry> {
    let Some(items) = edition.items() else {
        stage.first_rewards.retain(|reward| !is_currency(&reward.id));
        stage.drop_entries.retain(|drop| !is_currency(&drop.item_id));
        return Some(BattleEntry { edition, ticket_cost: 0, ticket_fail_return: 0 });
    };
    let original = edition == BattleEdition::Original;
    if original {
        if let Some(suffix) = stage.zone_id.strip_prefix("act11d7_") {
            stage.zone_id = format!("A003_{suffix}");
        }
        for drop in &mut stage.drop_entries {
            if is_currency(&drop.item_id) {
                drop.item_id = drop.item_id.trim_end_matches("_rep_1").to_owned();
            }
        }
    }
    // 两期共用首通进度。展示条目没有数量，按本期道具重建一次，避免首通重复发放。
    stage.first_rewards.retain(|reward| !is_currency(&reward.id));
    for reward in &mut stage.first_rewards {
        if reward.count == 0 && matches!(reward.item_type.as_str(), "FURN" | "CHAR") {
            reward.count = 1;
        }
    }
    let mut ticket_cost = 0;
    let mut first_coins = 0;
    let id = stage.stage_id.strip_prefix("a003_").unwrap_or(&stage.stage_id);
    let index = |number: &str| number.parse::<usize>().ok()?.checked_sub(1);
    if let Some(i) = index(id) {
        let (ticket, obsidian) = if original {
            // PRTS 的 OF 主舞台表混入复刻数量，首开三星定额按 2019 年各关逐局记录核对。
            let &(ap, ticket, obsidian) = [
                (8, 2, 8), (12, 3, 12), (16, 4, 16), (16, 0, 32),
                (16, 8, 0), (20, 5, 20), (20, 0, 40), (20, 10, 0),
            ].get(i)?;
            stage.ap_cost = ap;
            stage.ap_fail_return = ap - 1;
            stage.exp_gain = ap * 10;
            stage.gold_gain = ap * 10;
            stage.pass_favor = ap - 1;
            stage.complete_favor = ap;
            (ticket, obsidian)
        } else {
            // 复刻理智取关卡表，门票、黑曜石的三星数量取 PRTS「火蓝之心复刻」。
            *[(3, 12), (4, 16), (6, 24), (0, 48), (12, 0), (7, 28), (0, 60), (15, 0)].get(i)?
        };
        stage.complete_drops = NativeDropGroups::Weighted([
            RewardBundle::new(items.ticket, ticket, "ET_STAGE"),
            RewardBundle::new(items.obsidian, obsidian, "ACTIVITY_ITEM"),
        ].into_iter().filter(|item| item.count > 0)
            .map(|item| vec![(1, 3, Some(item))]).collect());
    } else if let Some(i) = id.strip_prefix('f').and_then(index) {
        ticket_cost = if !original {
            record.i64("EtCost")?
        } else if now < CARNIVAL_UPDATE {
            *[4, 6, 8].get(i)?
        } else {
            *[6, 10, 15, 20].get(i)?
        };
        first_coins = *[20, 20, 20, 30].get(i)?;
        // 复刻未公布 ±1 的分布，首开 F1、F2 样本不足 100 局，这些关卡在区间内等权抽取。
        let base = if original {
            [12, 21].get(i).copied()
        } else {
            [18, 35, 60, 80].get(i).copied()
        };
        if let Some(base) = base {
            let choices = (base - 1..=base + 1).enumerate().map(|(index, count)| {
                let item = RewardBundle::new(items.coin, count, "ACTIVITY_ITEM");
                (index as u64 + 1, 3, Some(item))
            }).collect();
            stage.complete_drops = NativeDropGroups::Weighted(vec![choices]);
        }
    } else if let Some(ex) = id.strip_prefix("ex") {
        if let Some(hard) = ex.strip_suffix("#f#") {
            first_coins = *[20, 30, 30, 30, 40, 0].get(index(hard)?)?;
        } else {
            let count = *[8, 8, 12, 12, 15, 15].get(index(ex)?)?;
            stage.first_rewards.push(RewardBundle::new(items.ticket, count, "ET_STAGE"));
        }
    }
    if first_coins > 0 {
        stage.first_rewards.push(RewardBundle::new(items.coin, first_coins, "ACTIVITY_ITEM"));
    }
    let ticket_fail_return = if original {
        (ticket_cost - 1).max(0)
    } else {
        record.i64("EtFailReturn")?.clamp(0, ticket_cost)
    };
    Some(BattleEntry { edition, ticket_cost, ticket_fail_return })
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
    round: crate::battle::activity::DropRound<'_>,
    edition: BattleEdition,
    special: &mut Vec<RewardBundle>,
) {
    if edition != BattleEdition::Original || round.started_at < CARNIVAL_UPDATE {
        return;
    }
    // 首开沿用 8 月 29 日调整前的波动，调整后只提高基准产出。复刻直接使用新版区间。
    let increase = match round.stage.stage_id.as_str() {
        "a003_f01" => 6,
        "a003_f02" => 14,
        "a003_f03" => 28,
        _ => return,
    };
    for item in special.iter_mut().filter(|item| item.id == "token_ObsidianCoin") {
        item.count += increase;
    }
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
