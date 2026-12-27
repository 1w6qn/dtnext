//! Authored edition and stage-reward tables for the event.

pub mod content {
    use crate::activities::shared::content::{Schedule, pairs, identifiers};
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeMap;
    use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;

    pub(in super::super) const TYPE: &str = "TYPE_ACT29SIDE";
    pub(in super::super) const FAVOR: [&str; 4] = [
        "char_245_cello",
        "char_4098_vvana",
        "char_4011_lessng",
        "char_4109_baslin",
    ];
    pub(crate) const ORIGINAL: &str = "act29side";
    pub(crate) const RERUN: &str = "act29sre";
    const ACTIVITY_IDS: [&str; 2] = [ORIGINAL, RERUN];
    const DETAIL: &str = "TypeAct29SideData";

    pub(in super::super) struct Activity {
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

    pub(in super::super) struct Recipe {
        pub fragments: Vec<String>,
        pub products: BTreeMap<String, String>,
        pub unarranged_product: String,
    }

    pub(in super::super) struct Product {
        pub group_id: String,
        pub recipe_id: Option<String>,
        pub orchestration: Option<String>,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in super::super) enum InvestigationKind {
        Daily,
        Major,
        Rare,
    }

    pub(in super::super) struct Investigation {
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

    pub(in super::super) fn active(package: &Package, now: i64) -> RuleResult<Option<Activity>> {
        active_id(package, now)
            .map(|id| load(package, id))
            .transpose()
    }

    pub(in super::super) fn load(package: &Package, id: &str) -> RuleResult<Activity> {
        let schedule = ACTIVITY_IDS
            .contains(&id).then(|| schedule(package, id)).flatten().or_bad_request("未知的循心觅迹活动")?;
        from_schedule(package, id, schedule)
    }

    fn from_schedule(package: &Package, id: &str, schedule: Schedule) -> RuleResult<Activity> {
        let activity = package
            .root(TABLE)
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
}

pub mod drops {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::activity::retro;
    use dtnext_rules_core::tables::ACTIVITY_TABLE;
    use crate::activities::shared::currency::ShopCoin;
    use crate::activities::shared::sidestory::Archive;
    use super::super::content::{active_id, FAVOR, ORIGINAL, RERUN, TYPE};

    pub(crate) const RETRO: &str = "permanent_sidestory_23_Zwillingsturme_im_Herbst";
    const ENTRY_STAGE: &str = "main_01-10";
    const COIN: &str = "act29side_token_erin";
    const FRAGMENTS: [&str; 4] = [
        "act29side_frag_1",
        "act29side_frag_2",
        "act29side_frag_3",
        "act29side_frag_4",
    ];

    fn original_item(id: &str) -> (&str, &str) {
        id.strip_suffix("_rep_1")
            .map_or((ORIGINAL, id), |id| (RERUN, id))
    }

    pub(crate) fn grant_activity_item(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
        let (activity, id) = original_item(&reward.id);
        if FRAGMENTS.contains(&id) {
            let path = ["activity", TYPE, activity, "fragmentBag", &reward.id];
            let count = state.get_i64_or_zero(&path);
            state.set_i64(&path, count.saturating_add(reward.count))?;
        } else if id == COIN {
            let shop = format!("shop_{activity}");
            ShopCoin::new(&shop, ["activity", TYPE, activity, "actCoin"])
                .credit_mirrors(state, reward.count)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    crate::activities::shared::sidestory::story_stages! {
        "act29side_", [RERUN, ORIGINAL], Archive::Activity(RETRO);
        active: active_id,
        entered: |state| crate::activities::shared::sidestory::stage_cleared(state, ENTRY_STAGE),
        allowed: |state, _, archived| !archived || retro::block_open(state, RETRO),
        entries: ["act29side_st01", "act29side_ex01", "act29side_s01"],
        favor: FAVOR,
    }

    fn fragment_drops(
        package: &Package, stage: &str, started_at: i64, battle_id: Option<&str>,
    ) -> RuleResult<Vec<RewardBundle>> {
        if !stage_belongs(stage) { return Ok(Vec::new()); }
        let Some(edition) = active_id(package, started_at) else { return Ok(Vec::new()) };
        let root = package.record(ACTIVITY_TABLE, "StageRewardsData", edition)
            .or_internal("原包缺少活动额外奖励目录")?;
        let mut ids = Vec::new();
        if let Some(items) = root.list("StageRewardsDict")
            .and_then(|list| list.find_by_str("Key", stage)).and_then(|r| r.list("Value"))
        {
            for row in items.records() {
                let id = row.nonempty_str("Id").or_internal("节符展示缺少物品编号")?;
                let (owner, base) = original_item(id);
                RuleError::internal_if(owner != edition || !FRAGMENTS.contains(&base), "额外节符与活动期次不符")?;
                ids.push(id);
            }
        }
        crate::battle::drop_patterns::event_items(package, edition, stage, started_at, &ids, battle_id)
    }

    pub(crate) fn require_battle_drops(package: &Package, stage: &str, started_at: i64, _first: bool) -> RuleResult {
        fragment_drops(package, stage, started_at, None).map(|_| ())
    }

    pub(crate) fn adjust_stage_drops(
        DropRound { package, started_at, stage, rank, .. }: DropRound<'_>, drops: &mut Drops, battle_id: &str,
    ) -> RuleResult {
        if !stage_belongs(&stage.stage_id) { return Ok(()); }
        let active = active_id(package, started_at);
        for rewards in [&mut drops.first, &mut drops.normal, &mut drops.additional] {
            rewards.retain(|reward| {
                let (edition, base) = original_item(&reward.id);
                (base != COIN && !FRAGMENTS.contains(&base)) || Some(edition) == active
            });
        }
        if rank == dtnext_rules_core::stage::COMPLETE_STATE {
            drops.additional.extend(fragment_drops(package, &stage.stage_id, started_at, Some(battle_id))?);
        }
        Ok(())
    }
}
