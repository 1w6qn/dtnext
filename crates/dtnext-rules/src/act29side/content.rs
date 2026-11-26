use std::collections::BTreeMap;

use dtnext_data::{Package, Record};

use crate::RuleError;
use crate::grant::RewardBundle;

pub(super) const TYPE: &str = "TYPE_ACT29SIDE";
pub(super) const FAVOR: [&str; 4] = [
    "char_245_cello",
    "char_4098_vvana",
    "char_4011_lessng",
    "char_4109_baslin",
];
pub(crate) const ORIGINAL: &str = "act29side";
pub(crate) const RERUN: &str = "act29sre";
const ACTIVITY_IDS: [&str; 2] = [ORIGINAL, RERUN];
const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";
const DETAIL: &str = "TypeAct29SideData";

pub(super) struct Activity {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub unlock_stage: String,
    pub fragments: Vec<String>,
    pub recipes: BTreeMap<String, Recipe>,
    pub products: BTreeMap<String, Product>,
    pub rare_product: String,
    pub investigations: BTreeMap<String, Investigation>,
    pub daily: Vec<String>,
    pub major: Vec<String>,
    pub rare: Vec<String>,
    pub wrong_tips_trigger: i64,
}

pub(super) struct Recipe {
    pub fragments: Vec<String>,
    pub products: BTreeMap<String, String>,
    pub unarranged_product: String,
}

pub(super) struct Product {
    pub group_id: String,
    pub recipe_id: Option<String>,
    pub orchestration: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InvestigationKind {
    Daily,
    Major,
    Rare,
}

pub(super) struct Investigation {
    pub kind: InvestigationKind,
    pub story_id: String,
    pub reward: Option<RewardBundle>,
}

struct Schedule {
    start: i64,
    end: i64,
}

fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    // PC 2.7.71 的 Act29sideEntryTuningViewModel 在超过 EndTime 时关闭玩法入口。
    // 复刻的 act29sre_invest 跨日追踪也在 EndTime 截止。
    (activity_type == TYPE
        && basic.str("Id") == Some(id)
        && start > 0
        && start <= end
        && end <= reward_end)
        .then_some(Schedule { start, end })
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    ACTIVITY_IDS.into_iter().find(|id| {
        schedule(package, id).is_some_and(|window| (window.start..=window.end).contains(&now))
    })
}

pub(super) fn active(package: &Package, now: i64) -> Result<Option<Activity>, RuleError> {
    active_id(package, now)
        .map(|id| load(package, id))
        .transpose()
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let schedule = ACTIVITY_IDS
        .contains(&id)
        .then(|| schedule(package, id))
        .flatten()
        .ok_or_else(|| RuleError::bad_request("未知的循心觅迹活动"))?;
    from_schedule(package, id, schedule)
}

fn from_schedule(package: &Package, id: &str, schedule: Schedule) -> Result<Activity, RuleError> {
    let activity = package
        .root_record(TABLE, CLASS)
        .and_then(|root| root.table("Activity"))
        .ok_or_else(|| missing("Activity"))?;
    let detail = records(activity, DETAIL)?
        .into_iter()
        .find_map(|(key, row)| (key == id).then_some(row))
        .ok_or_else(|| missing(DETAIL))?;
    let constants = detail
        .table("ConstData")
        .ok_or_else(|| missing("ConstData"))?;
    let fragments = sorted_ids(detail, "FragDataMap")?;
    let recipes = records(detail, "FormDataMap")?
        .into_iter()
        .map(|(key, row)| Ok((key.to_owned(), recipe(row)?)))
        .collect::<Result<BTreeMap<_, _>, RuleError>>()?;
    let products = records(detail, "ProductDataMap")?
        .into_iter()
        .map(|(key, row)| {
            Ok((
                key.to_owned(),
                Product {
                    group_id: text(row, "GroupId")?,
                    recipe_id: nonempty(row, "FormId").map(str::to_owned),
                    orchestration: nonempty(row, "OrcheId").map(str::to_owned),
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>, RuleError>>()?;
    let mut rare_products = products
        .iter()
        .filter(|(_, product)| product.recipe_id.is_none());
    let (rare_product, _) = rare_products
        .next()
        .ok_or_else(|| missing("ProductDataMap"))?;
    if rare_products.next().is_some() {
        return Err(missing("ProductDataMap"));
    }

    let mut investigations = BTreeMap::new();
    let mut daily = Vec::new();
    for (key, row) in records(detail, "InvestDataMap")? {
        let investigation = investigation(package, row)?;
        if investigation.kind == InvestigationKind::Daily {
            daily.push(key.to_owned());
        }
        investigations.insert(key.to_owned(), investigation);
    }
    let major = string_list(detail, "MajorInvestIdList")?;
    let rare = string_list(detail, "RareInvestIdList")?;
    if daily.is_empty()
        || major.is_empty()
        || rare.len() != 1
        || major.iter().any(|id| {
            investigations.get(id).map(|item| item.kind) != Some(InvestigationKind::Major)
        })
        || rare
            .iter()
            .any(|id| investigations.get(id).map(|item| item.kind) != Some(InvestigationKind::Rare))
    {
        return Err(missing("InvestDataMap"));
    }

    let wrong_tips_trigger = constants
        .i64("WrongTipsTriggerTime")
        .filter(|&value| value > 0)
        .ok_or_else(|| missing("WrongTipsTriggerTime"))?;

    Ok(Activity {
        id: id.to_owned(),
        start: schedule.start,
        end: schedule.end,
        unlock_stage: text(constants, "UnlockLevelId")?,
        fragments,
        recipes,
        rare_product: rare_product.to_owned(),
        products,
        investigations,
        daily,
        major,
        rare,
        wrong_tips_trigger,
    })
}

fn recipe(row: Record<'_>) -> Result<Recipe, RuleError> {
    let field = "ProductIdDict";
    let list = row.list(field).ok_or_else(|| missing(field))?;
    let mut products = BTreeMap::new();
    for index in 0..list.len() {
        let entry = list.table(index).ok_or_else(|| missing(field))?;
        products.insert(text(entry, "Key")?, text(entry, "Value")?);
    }
    let mut fragments = string_list(row, "FragIdList")?;
    fragments.sort_unstable();
    Ok(Recipe {
        fragments,
        products,
        unarranged_product: text(row, "WithoutOrcheProductId")?,
    })
}

fn investigation(package: &Package, row: Record<'_>) -> Result<Investigation, RuleError> {
    let kind = match row.i64("InvestType").unwrap_or(0) {
        0 => InvestigationKind::Major,
        1 => InvestigationKind::Rare,
        2 => InvestigationKind::Daily,
        _ => return Err(missing("InvestType")),
    };
    let reward = row
        .table("Reward")
        .map(|record| RewardBundle::from_record(package, record));
    Ok(Investigation {
        kind,
        story_id: text(row, "StoryId")?,
        reward,
    })
}

fn sorted_ids(row: Record<'_>, field: &str) -> Result<Vec<String>, RuleError> {
    let mut entries = records(row, field)?;
    entries.sort_by_key(|(id, row)| (row.i64("SortId").unwrap_or_default(), *id));
    Ok(entries.into_iter().map(|(id, _)| id.to_owned()).collect())
}

fn records<'a>(row: Record<'a>, field: &str) -> Result<Vec<(&'a str, Record<'a>)>, RuleError> {
    let list = row.list(field).ok_or_else(|| missing(field))?;
    (0..list.len())
        .map(|index| {
            let entry = list.table(index).ok_or_else(|| missing(field))?;
            let key = nonempty(entry, "Key").ok_or_else(|| missing(field))?;
            let value = entry.table("Value").ok_or_else(|| missing(field))?;
            Ok((key, value))
        })
        .collect()
}

fn string_list(row: Record<'_>, field: &str) -> Result<Vec<String>, RuleError> {
    let list = row.list(field).ok_or_else(|| missing(field))?;
    (0..list.len())
        .map(|index| {
            list.str(index)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| missing(field))
        })
        .collect()
}

fn nonempty<'a>(row: Record<'a>, field: &str) -> Option<&'a str> {
    row.str(field).filter(|value| !value.is_empty())
}

fn text(row: Record<'_>, field: &str) -> Result<String, RuleError> {
    nonempty(row, field)
        .map(str::to_owned)
        .ok_or_else(|| missing(field))
}

fn missing(field: &str) -> RuleError {
    RuleError::internal(format!("循心觅迹内容字段无效：{field}"))
}
