use super::{
    OriginalDefense, OriginalMilestone, OriginalOffense, OriginalSeason, OriginalStage,
    ORIGINAL_ACTIVITY,
};
use dtnext_data::{record::key_values, Package, Record};
use dtnext_rules_core::activity::tables::verified_basic;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::stage::{
    prerequisites, STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER,
};
use dtnext_rules_core::tables::{ACTIVITY_CLASS, ACTIVITY_TABLE};
use std::collections::{BTreeMap, BTreeSet};

fn detail(package: &Package) -> Option<Record<'_>> {
    let activity = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
        .table("Activity")?;
    // 初代 schema 中该容器曾以 enum 名导出，用记录类型定位同一个原生字段。
    let field = package
        .class(activity.class_name())?
        .fields
        .iter()
        .find(|field| field.ty == "vec:dict__string__clz_Torappu_ActVecBreakData")?;
    let mut rows =
        key_values(activity.list(&field.name)).filter(|(id, _)| *id == ORIGINAL_ACTIVITY);
    let (_, row) = rows.next()?;
    rows.next().is_none().then_some(row)
}

fn stage(package: &Package, id: &str, window: (i64, i64)) -> Option<OriginalStage> {
    let row = package.record(STAGE_TABLE, STAGES_CONTAINER, id)?;
    let period = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, id)?;
    let (start, end) = (period.i64("StartTs")?, period.i64("EndTs")?);
    if id.split_once('_')?.0 != ORIGINAL_ACTIVITY
        || row.str("StageId")? != id
        || !(window.0 <= start && start <= end && end <= window.1)
    {
        return None;
    }
    let conditions = row.list("UnlockCondition")?;
    let prerequisites: Vec<_> = prerequisites(package, &row)
        .map(|(id, rank)| (id.to_owned(), rank))
        .collect();
    if prerequisites.is_empty() || prerequisites.len() != conditions.len() {
        return None;
    }
    Some(OriginalStage {
        id: id.to_owned(),
        start,
        end,
        prerequisites,
    })
}

fn dictionary<'a>(
    detail: Record<'a>,
    field: &str,
    size: usize,
) -> Option<BTreeMap<&'a str, Record<'a>>> {
    let list = detail.list(field)?;
    let rows: BTreeMap<_, _> = key_values(Some(list)).collect();
    (list.len() == size && rows.len() == size).then_some(rows)
}

fn in_order<T>(mut rows: Vec<(i64, T)>) -> Option<Vec<T>> {
    rows.sort_by_key(|(order, _)| *order);
    if rows.first()?.0 <= 0 || rows.windows(2).any(|rows| rows[0].0 == rows[1].0) {
        return None;
    }
    Some(rows.into_iter().map(|(_, row)| row).collect())
}

fn points(package: &Package, reward: Record<'_>, token: &str) -> Option<i64> {
    let bundle = RewardBundle::try_from_record(package, reward, |id| id == token).ok()?;
    (bundle.item_type == "ACTIVITY_ITEM").then_some(bundle.count)
}

pub(super) fn load(package: &Package) -> Option<OriginalSeason> {
    let basic = verified_basic(package, ORIGINAL_ACTIVITY, "VEC_BREAK")?;
    let detail = detail(package)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    if !(0 < start && start <= end && end <= reward_end) {
        return None;
    }
    let window = (start, end);
    let token = detail.table("ConstData")?.nonempty_str("MilestoneItemId")?;
    let offense_rows = dictionary(detail, "OffenseStageDict", 8)?;
    let defense_rows = dictionary(detail, "DefenseStageDict", 8)?;
    let buff_rows = dictionary(detail, "BattleBuffDict", 8)?;
    let offense = in_order(
        offense_rows
            .iter()
            .map(|(&id, row)| {
                let level = row.i64("Level")?;
                Some((
                    level,
                    OriginalOffense {
                        stage: stage(package, id, window)?,
                        level,
                        first: points(package, row.table("FirstReward")?, token)?,
                        repeat: points(package, row.table("CommonReward")?, token)?,
                    },
                ))
            })
            .collect::<Option<_>>()?,
    )?;

    let mut buffs = BTreeSet::new();
    let defense = in_order(
        defense_rows
            .into_iter()
            .map(|(id, row)| {
                let buff = row.nonempty_str("BuffId")?;
                let limit = usize::try_from(row.i64("DefenseCharLimit")?).ok()?;
                if offense_rows.contains_key(id)
                    || limit == 0
                    || buff_rows.get(buff)?.str("BuffId")? != buff
                    || !buffs.insert(buff)
                {
                    return None;
                }
                Some((
                    row.i64("SortId")?,
                    OriginalDefense {
                        stage: stage(package, id, window)?,
                        limit,
                        buff: buff.to_owned(),
                        first: points(package, row.table("Reward")?, token)?,
                    },
                ))
            })
            .collect::<Option<_>>()?,
    )?;

    let list = detail.list("MilestoneList")?;
    if list.len() != 65 {
        return None;
    }
    let mut ids = BTreeSet::new();
    let milestones = in_order(
        list.records()
            .map(|row| {
                let id = row.nonempty_str("MilestoneId")?;
                let points = row.i64("TokenNum")?;
                let available = row.i64("AvailTime")?;
                if points <= 0 || !(start..=reward_end).contains(&available) || !ids.insert(id) {
                    return None;
                }
                Some((
                    row.i64("OrderId")?,
                    OriginalMilestone {
                        id: id.to_owned(),
                        points,
                        available,
                        reward: RewardBundle::try_from_record(
                            package,
                            row.table("Reward")?,
                            |_| true,
                        )
                        .ok()?,
                    },
                ))
            })
            .collect::<Option<_>>()?,
    )?;
    if milestones.len() != list.len() {
        return None;
    }

    Some(OriginalSeason {
        start,
        end,
        reward_end,
        point_item: token.to_owned(),
        offense,
        defense,
        milestones,
    })
}
