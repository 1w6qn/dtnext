use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;

pub(super) const TYPE: &str = "TYPE_ACT12SIDE";
pub(super) const ORIGINAL: &str = "act12side";
pub(super) const RERUN: &str = "act12sre";
pub(super) const IDS: [&str; 2] = [ORIGINAL, RERUN];
pub(super) const MAIN_ENTRY: &str = "main_01-10";
pub(super) const CHARMS: &str = "charm_table";
pub(super) const CHARM_LIST: &str = "CharmList";

pub(super) struct Window<'a> {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub shop: &'a str,
}

pub(super) fn window<'a>(package: &'a Package, id: &str) -> Option<Window<'a>> {
    if !IDS.contains(&id) {
        return None;
    }
    let row = package.record(TABLE, "BasicInfo", id)?;
    let (start, end, reward_end) = crate::activities::shared::window::validated_times(row)?;
    let shop = row.nonempty_str("TemplateShopId")?;
    Some(Window {
        start,
        end,
        reward_end,
        shop,
    })
}

pub(super) fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activities::shared::tables::first_detail(package, "TypeAct12SideData", id)
}

pub(super) fn constants<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    detail(package, id)?.table("ConstData")
}

pub(super) fn photos<'a>(package: &'a Package, id: &str) -> impl Iterator<Item = Record<'a>> {
    detail(package, id)
        .and_then(|row| row.list("PhotoList"))
        .into_iter()
        .flat_map(|rows| rows.records())
        .filter_map(|row| row.table("Value"))
}

pub(super) struct Milestone<'a> {
    pub id: &'a str,
    pub order: i64,
    pub points: i64,
    pub reward: RewardBundle,
}

pub(super) fn milestones<'a>(package: &'a Package, id: &str) -> RuleResult<Vec<Milestone<'a>>> {
    let rows = detail(package, id)
        .and_then(|row| row.list("MileStoneInfoList")).or_internal("多索雷斯假日缺少荣誉陈列区配置")?;
    let mut result: Vec<_> = (0..rows.len())
        .map(|index| {
            let parse = || {
                let row = rows.table(index)?;
                let reward = RewardBundle::from_record(package, row.table("Item")?);
                Some(Milestone {
                    id: row.str("MileStoneId")?,
                    order: row.i64("OrderId")?,
                    points: row.i64("TokenNum")?,
                    reward,
                })
            };
            parse().or_internal("多索雷斯假日里程碑配置无效")
        })
        .collect::<Result<_, _>>()?;
    result.sort_unstable_by_key(|row| (row.order, row.id));
    Ok(result)
}

pub(super) fn charm<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    package.record(CHARMS, CHARM_LIST, id)
}

pub(super) fn price(row: Record<'_>, edition: &str) -> Option<i64> {
    let price = row.i64("Price")?;
    // 当前表使用复刻后的回收价。原版价见 PRTS 多索雷斯假日/标志物一览。
    Some(
        match (
            edition,
            row.i64_or_zero("Rarity"),
            row.str("Id")?,
        ) {
            (ORIGINAL, 1, _) => 20,
            (ORIGINAL, 2, _) => 40,
            (ORIGINAL, 3, "charm_coin_4") => 150,
            (ORIGINAL, 3, "trap_oxygen_3") => 60,
            _ => price,
        },
    )
}

pub(super) fn repeat_reward(package: &Package, item_id: &str, count: i64) -> Option<RewardBundle> {
    let entries = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    entries.records()
        .find_map(|entry| {
            let item = entry.table("Item")?;
            if item.str("Id") != Some(item_id) || item.i64("Count")? < count {
                return None;
            }
            let mut reward = RewardBundle::from_record(package, entry.table("ReplicateTokenItem")?);
            if reward.id != "REP_COIN" || reward.item_type != "REP_COIN" || reward.count <= 0 {
                return None;
            }
            reward.count = reward.count.checked_mul(count)?;
            Some(reward)
        })
}

pub(super) fn random_stage_charms<'a>(package: &'a Package, id: &str, stage: &str) -> Vec<&'a str> {
    let Some(rows) = package
        .record(TABLE, "StageRewardsData", id)
        .and_then(|row| row.list("StageRewardsDict"))
    else {
        return Vec::new();
    };
    let Some(pool) = rows.records()
        .find(|row| row.str("Key") == Some(stage))
        .and_then(|row| row.list("Value"))
    else {
        return Vec::new();
    };
    let mut result: Vec<_> = pool.records()
        .filter(|row| row.i64("DropType") == Some(9))
        .filter_map(|row| row.str("Id"))
        .collect();
    result.sort_unstable();
    result.dedup();
    result
}
