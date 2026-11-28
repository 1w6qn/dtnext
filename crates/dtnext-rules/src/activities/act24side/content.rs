use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;
use crate::RuleError;

use super::COLLAB_SEQUEL;

pub(super) const TYPE: &str = "TYPE_ACT24SIDE";
pub(super) const ORIGINAL: &str = "act24side";
pub(super) const RERUN: &str = "act24sre";
pub(super) const IDS: [&str; 3] = [RERUN, ORIGINAL, COLLAB_SEQUEL];

const TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";
const ITEM_TYPE: &str = "enum__Torappu_ItemType";

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) struct Activity<'a> {
    pub window: Window,
    pub tool_limit: usize,
    pub meal_day_limit: i64,
    pub cannot_use_tools: BTreeSet<&'a str>,
    pub tools: BTreeMap<&'a str, Tool<'a>>,
    pub meals: BTreeMap<&'a str, Meal>,
    pub melding_prices: BTreeMap<&'a str, i64>,
    pub boxes: BTreeMap<&'a str, Box<'a>>,
    pub stage_drops: BTreeMap<&'a str, Vec<Drop<'a>>>,
    pub hunt_entries: BTreeMap<&'a str, &'a str>,
    pub hunt_reward: Option<RewardBundle>,
    pub stage_unlock_items: BTreeMap<&'a str, &'a str>,
}

pub(super) struct Tool<'a> {
    pub sort_id: i64,
    pub stage_id: Option<&'a str>,
}

pub(super) struct Meal {
    pub cost: i64,
    pub ap: i64,
    pub reward: RewardBundle,
}

pub(super) struct Box<'a> {
    pub cost: i64,
    pub limit: i64,
    pub goods: Vec<Good<'a>>,
}

pub(super) struct Good<'a> {
    pub id: &'a str,
    pub order: i64,
    pub reward: RewardBundle,
    pub total_count: i64,
    pub limited: bool,
    pub weight: i64,
}

pub(super) struct Drop<'a> {
    pub id: &'a str,
    pub item_type: &'a str,
    pub kind: DropKind,
    pub occurrence: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DropKind {
    Normal,
    Complete,
}

pub(super) fn window(package: &Package, id: &str) -> Option<Window> {
    if !IDS.contains(&id) {
        return None;
    }
    let row = package.record(TABLE, "BasicInfo", id)?;
    let kind = package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)?;
    let start = row.i64("StartTime")?;
    let end = row.i64("EndTime")?;
    let reward_end = row.i64("RewardEndTime")?;
    (kind == TYPE && start > 0 && start <= end && end <= reward_end).then_some(Window {
        start,
        end,
        reward_end,
    })
}

pub(super) fn active(package: &Package, stage: &str, now: i64) -> Option<&'static str> {
    let editions: &[_] = if stage.starts_with("act50side_") {
        &[COLLAB_SEQUEL]
    } else {
        &[RERUN, ORIGINAL]
    };
    editions.iter().copied()
        .find(|id| window(package, id).is_some_and(|w| (w.start..=w.end).contains(&now)))
}

pub(super) fn stage_open(
    package: &Package,
    activity_id: &str,
    stage: &str,
    now: i64,
) -> Option<bool> {
    let window = window(package, activity_id)?;
    let zone = package
        .record("stage_table", "Stages", stage)?
        .str("ZoneId")?;
    let (edition, section) = zone.rsplit_once('_')?;
    if !IDS.contains(&edition) || (edition == COLLAB_SEQUEL) != (activity_id == COLLAB_SEQUEL) {
        return None;
    }
    // 共用关卡记录指向当前包的版本，分区窗口按请求的活动版本查询。
    let zone_id = format!("{activity_id}_{section}");
    let zone = package.record("zone_table", "ZoneValidInfo", &zone_id)?;
    let start = window.start.max(zone.i64("StartTs")?);
    let end = window.end.min(zone.i64("EndTs")?);
    Some((start..=end).contains(&now))
}

pub(super) fn load<'a>(package: &'a Package, id: &str) -> Result<Activity<'a>, RuleError> {
    let window = window(package, id).ok_or_else(|| RuleError::bad_request("未知的狩猎活动"))?;
    detail(package, id)
        .and_then(|row| read_activity(package, window, row))
        .ok_or_else(|| RuleError::internal(format!("狩猎活动配置无效 {id}")))
}

pub(super) fn stage_unlock_item<'a>(package: &'a Package, id: &str, stage: &str) -> Option<&'a str> {
    rows(detail(package, id)?.list("StageIdToUnlockItemIdDict")?)
        .flatten()
        .find(|row| row.str("Key") == Some(stage))?
        .str("Value")
}

pub(super) fn hunt_entries<'a>(package: &'a Package, id: &str) -> Option<BTreeMap<&'a str, &'a str>> {
    read_hunt_entries(detail(package, id)?)
}

fn read_hunt_entries(row: Record<'_>) -> Option<BTreeMap<&str, &str>> {
    dictionary(row, "HuntDatabaseDict", |entry| {
        Some(entry.table("Value")?.str("SecretTaskItemId").unwrap_or_default())
    })
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let entries = package
        .root_record(TABLE, ROOT)?
        .table("Activity")?
        .list("TypeAct24SideData")?;
    rows(entries)
        .flatten()
        .find(|entry| entry.str("Key") == Some(id))?
        .table("Value")
}

fn read_activity<'a>(
    package: &'a Package,
    window: Window,
    row: Record<'a>,
) -> Option<Activity<'a>> {
    let constants = row.table("ConstData")?;
    let tools = dictionary(row, "ToolDataList", |entry| {
        read_tool(package, entry.table("Value")?)
    })?;
    let meals = dictionary(row, "MealDataList", |entry| {
        read_meal(package, entry.table("Value")?)
    })?;
    let melding_prices = dictionary(row, "MeldingDict", |entry| {
        positive(entry.table("Value")?, "MeldingPrice")
    })?;
    let boxes = read_boxes(package, row)?;
    let stage_drops = dictionary(row, "MeldingDropDict", |entry| {
        let drops = entry.table("Value")?.list("DisplayDetailRewards")?;
        rows(drops).map(|drop| read_drop(package, drop?)).collect()
    })?;
    let meal_day_limit = constants.i64("MealDayTimesLimit").unwrap_or_default();
    if tools.is_empty()
        || (meal_day_limit > 0 && meals.is_empty())
        || melding_prices.is_empty()
        || boxes.is_empty()
        || stage_drops.is_empty()
    {
        return None;
    }
    let cannot_use_tools =
        constants
            .list("StageCanNotUseToTool")
            .map_or_else(BTreeSet::new, |stages| {
                (0..stages.len())
                    .filter_map(|index| stages.str(index))
                    .collect()
            });
    let hunt_entries = read_hunt_entries(row)?;
    let hunt_reward = match constants
        .i64("HunterGuideRewardItemCount")
        .unwrap_or_default()
    {
        0 => None,
        count if count > 0 => Some(RewardBundle::new(
            name(constants, "HunterGuideRewardItemId")?,
            count,
            name(constants, "HunterGuideRewardItemType")?,
        )),
        _ => return None,
    };
    Some(Activity {
        window,
        tool_limit: usize::try_from(positive(constants, "ToolMaximum")?).ok()?,
        meal_day_limit,
        cannot_use_tools,
        tools,
        meals,
        melding_prices,
        boxes,
        stage_drops,
        hunt_entries,
        hunt_reward,
        stage_unlock_items: dictionary(row, "StageIdToUnlockItemIdDict", |entry| {
            name(entry, "Value")
        })?,
    })
}

fn read_tool<'a>(package: &'a Package, row: Record<'a>) -> Option<Tool<'a>> {
    // 官表的 ToolStageId 为空，解锁关卡取对应版本的道具说明。
    let stage_id = name(row, "ToolStageId")
        .or_else(|| match row.str("ToolId")? {
            "tool_trap" => Some("act24side_02"),
            "tool_wirebug" => Some("act24side_03"),
            "tool_flashbomb" => Some("act24side_05"),
            "tool_bomb" => Some("act24side_07"),
            "skill_turn" => Some("act50side_tr01"),
            "skill_gp" => Some("act50side_03"),
            "skill_fly" => Some("act50side_05"),
            "skill_stop" => Some("act50side_06"),
            _ => None,
        })
        .and_then(|id| package.record("stage_table", "Stages", id)?.str("StageId"));
    Some(Tool {
        sort_id: positive(row, "SortId")?,
        stage_id,
    })
}

fn read_meal(package: &Package, row: Record<'_>) -> Option<Meal> {
    let reward = RewardBundle::from_record(package, row.table("MealRewardItemInfo")?);
    if reward.id.is_empty() || reward.count <= 0 || reward.item_type != "ACTIVITY_ITEM" {
        return None;
    }
    Some(Meal {
        cost: positive(row, "MealCost")?,
        ap: positive(row, "MealRewardAP")?,
        reward,
    })
}

fn read_boxes<'a>(package: &'a Package, row: Record<'a>) -> Option<BTreeMap<&'a str, Box<'a>>> {
    let goods = dictionary(row, "MeldingGachaBoxGoodDataMap", |entry| {
        entry.list("Value")
    })?;
    dictionary(row, "MeldingGachaBoxDataList", |entry| {
        let id = name(entry, "Key")?;
        let info = entry.table("Value")?;
        let mut items: Vec<_> = rows(*goods.get(id)?)
            .map(|good| read_good(package, id, good?))
            .collect::<Option<_>>()?;
        if items.is_empty() {
            return None;
        }
        items.sort_unstable_by_key(|item| (item.order, item.id));
        Some(Box {
            cost: positive(info, "GachaCost")?,
            limit: positive(info, "GachaTimesLimit")?,
            goods: items,
        })
    })
}

fn read_good<'a>(package: &'a Package, box_id: &str, row: Record<'a>) -> Option<Good<'a>> {
    let gacha_type = package.enum_name(
        "enum__Torappu_Act24SideData_MeldingGoodGachaType",
        row.i64("GachaType")?,
    )?;
    let limited = match gacha_type {
        "LIMITED" => true,
        "UNLIMITED" => false,
        _ => return None,
    };
    let total_count = row.i64("TotalCount").unwrap_or_default();
    if row.str("GachaBoxId") != Some(box_id) || total_count < 0 || (limited && total_count == 0) {
        return None;
    }
    Some(Good {
        id: name(row, "GoodId")?,
        order: positive(row, "OrderId")?,
        reward: RewardBundle::new(
            name(row, "ItemId")?,
            positive(row, "PerCount")?,
            package.enum_name(ITEM_TYPE, row.i64("ItemType")?)?,
        ),
        total_count,
        limited,
        weight: row.i64("Weight").unwrap_or_default(),
    })
}

fn read_drop<'a>(package: &'a Package, row: Record<'a>) -> Option<Drop<'a>> {
    let kind = match package.enum_name("enum__Torappu_StageDropType", row.i64("DropType")?)? {
        "NORMAL" => DropKind::Normal,
        "COMPLETE" => DropKind::Complete,
        _ => return None,
    };
    Some(Drop {
        id: name(row, "Id")?,
        item_type: package.enum_name(ITEM_TYPE, row.i64("Type")?)?,
        kind,
        occurrence: package.enum_name(
            "enum__Torappu_OccPer",
            row.i64("OccPercent").unwrap_or_default(),
        )?,
    })
}

fn dictionary<'a, V>(
    row: Record<'a>,
    field: &str,
    mut read: impl FnMut(Record<'a>) -> Option<V>,
) -> Option<BTreeMap<&'a str, V>> {
    row.list(field)
        .into_iter()
        .flat_map(rows)
        .map(|entry| {
            let entry = entry?;
            Some((name(entry, "Key")?, read(entry)?))
        })
        .collect()
}

fn rows(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |index| list.table(index))
}

fn name<'a>(row: Record<'a>, field: &str) -> Option<&'a str> {
    row.str(field).filter(|value| !value.is_empty())
}

fn positive(row: Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|&value| value > 0)
}
