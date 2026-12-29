use crate::activities::shared::content::{Schedule, pairs, identifiers};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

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

// 复刻的跨日追踪也在 EndTime 截止。
fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    Schedule::verified(package, id, TYPE)
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    ACTIVITY_IDS.into_iter().find(|id| {
        schedule(package, id).is_some_and(|window| window.playing(now))
    })
}

pub(super) fn active(package: &Package, now: i64) -> RuleResult<Option<Activity>> {
    active_id(package, now)
        .map(|id| load(package, id))
        .transpose()
}

pub(super) fn load(package: &Package, id: &str) -> RuleResult<Activity> {
    let schedule = ACTIVITY_IDS
        .contains(&id).then(|| schedule(package, id)).flatten().or_bad_request("未知的循心觅迹活动")?;
    from_schedule(package, id, schedule)
}

fn from_schedule(package: &Package, id: &str, schedule: Schedule) -> RuleResult<Activity> {
    let activity = package.activity_data()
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
        .collect::<RuleResult<BTreeMap<_, _>>>()?;
    let products = records(detail, "ProductDataMap")?
        .into_iter()
        .map(|(key, row)| {
            Ok((
                key.to_owned(),
                Product {
                    group_id: text(row, "GroupId")?,
                    recipe_id: row.nonempty_str("FormId").map(str::to_owned),
                    orchestration: row.nonempty_str("OrcheId").map(str::to_owned),
                },
            ))
        })
        .collect::<RuleResult<BTreeMap<_, _>>>()?;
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

fn recipe(row: Record<'_>) -> RuleResult<Recipe> {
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

fn investigation(package: &Package, row: Record<'_>) -> RuleResult<Investigation> {
    let kind = match row.enum_name("InvestType", "enum__Torappu_Act29SideData_Act29SideInvestType") {
        Some("MAJOR") => InvestigationKind::Major,
        Some("RARE") => InvestigationKind::Rare,
        Some("NORMAL") => InvestigationKind::Daily,
        _ => return Err(missing("InvestType")),
    };
    let reward = row
        .table("Reward")
        .map(|record| RewardBundle::from_record(package, record)).transpose()?;
    Ok(Investigation {
        kind,
        story_id: text(row, "StoryId")?,
        reward,
    })
}

fn sorted_ids(row: Record<'_>, field: &str) -> RuleResult<Vec<String>> {
    let mut entries = records(row, field)?.into_iter()
        .map(|(id, row)| Ok((row.require_i64("SortId")?, id)))
        .collect::<RuleResult<Vec<_>>>()?;
    entries.sort_unstable();
    Ok(entries.into_iter().map(|(_, id)| id.to_owned()).collect())
}

fn records<'a>(row: Record<'a>, field: &str) -> RuleResult<Vec<(&'a str, Record<'a>)>> {
    row.list(field).and_then(|list| pairs(list).collect()).ok_or_else(|| missing(field))
}

fn string_list(row: Record<'_>, field: &str) -> RuleResult<Vec<String>> {
    row.list(field).and_then(identifiers).ok_or_else(|| missing(field))
}

fn text(row: Record<'_>, field: &str) -> RuleResult<String> {
    row.nonempty_str(field)
        .map(str::to_owned)
        .ok_or_else(|| missing(field))
}

fn missing(field: &str) -> RuleError {
    RuleError::internal(format!("循心觅迹内容字段无效：{field}"))
}
