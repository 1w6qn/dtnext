//! The carving activity's authored stage and course catalogue.

pub mod content {
    use crate::activities::shared::content::{rows, positive, identifiers, pairs};
    use crate::activities::shared::milestone::Milestone;
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeMap;
    use dtnext_data::List;

    pub(in super::super) const ACTIVITY_TYPE: &str = "TYPE_ACT35SIDE";

    pub(in super::super) struct Activity {
        pub id: String,
        pub start_ts: i64,
        pub end_ts: i64,
        pub reward_end_ts: i64,
        pub is_replicate: bool,
        pub entry_requirement: String,
        pub campaign_stage: String,
        pub campaign_enemy_count: i64,
        pub card_max_level: i64,
        pub max_slots: i64,
        pub offers: usize,
        pub initial_slots: i64,
        pub bonus_material: String,
        pub challenges: BTreeMap<String, Challenge>,
        pub rounds: BTreeMap<String, Round>,
        pub tasks: BTreeMap<String, Task>,
        pub cards: BTreeMap<String, Card>,
        pub ratings: BTreeMap<String, i64>,
        pub milestones: Vec<Milestone>,
    }

    pub(in super::super) struct Challenge {
        pub open_time: i64,
        pub prerequisite: Option<String>,
        pub pass_round: i64,
        pub first_clear_points: i64,
        pub round_ids: Vec<String>,
    }

    pub(in super::super) struct Round {
        pub target: i64,
        pub random_material: bool,
        pub materials: BTreeMap<String, i64>,
        pub pass_coins: i64,
    }

    pub(in super::super) struct Task {
        pub material: String,
        pub amount: i64,
        pub coins: i64,
    }

    pub(in super::super) struct Card {
        pub rank: i64,
        pub levels: BTreeMap<i64, Recipe>,
    }

    pub(in super::super) struct Recipe {
        pub inputs: BTreeMap<String, i64>,
        pub outputs: BTreeMap<String, i64>,
    }

    struct Schedule {
        start: i64,
        end: i64,
        reward_end: i64,
        is_replicate: bool,
    }

    pub(in super::super) fn load(package: &Package, id: &str) -> RuleResult<Activity> {
        let schedule =
            schedule(package, id).or_bad_request("未知的宝石铭刻活动")?;
        details(package)
            .find_map(|(key, row)| (key == id).then_some(row))
            .and_then(|row| read_activity(package, id, schedule, row))
            .ok_or_else(|| invalid_content(id))
    }

    pub(in super::super) fn active(package: &Package, now: i64) -> RuleResult<Option<Activity>> {
        details(package)
            .filter_map(|(id, row)| {
                let schedule = schedule(package, id)?;
                (schedule.start..=schedule.reward_end)
                    .contains(&now)
                    .then_some((id, row, schedule))
            })
            .max_by_key(|(id, _, schedule)| (schedule.start, *id))
            .map(|(id, row, schedule)| {
                read_activity(package, id, schedule, row).ok_or_else(|| invalid_content(id))
            })
            .transpose()
    }

    fn schedule(package: &Package, id: &str) -> Option<Schedule> {
        let basic = crate::activities::shared::tables::verified_basic(package, id, ACTIVITY_TYPE)?;
        let (start, end, reward_end) = crate::activities::shared::window::validated_times(basic)?;
        Some(Schedule {
            start,
            end,
            reward_end,
            is_replicate: basic.bool("IsReplicate").unwrap_or_default(),
        })
    }

    fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
        crate::activities::shared::tables::detail_entries(package, "TypeAct35SideData")
    }

    pub(in super::super) fn passed_courses(
        package: &Package,
        activity_id: &str,
        records: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<i64> {
        let (_, activity) = details(package).find(|(id, _)| *id == activity_id)?;
        let courses = activity.list("ChallengeDataMap")?;
        Some(
            rows(courses)
                .flatten()
                .filter(|row| {
                    let Some(best) = row
                        .str("Key")
                        .and_then(|id| records.get(id))
                        .and_then(serde_json::Value::as_i64)
                    else {
                        return false;
                    };
                    row.table("Value")
                        .and_then(|course| positive(course, "PassRound"))
                        .is_some_and(|pass| best >= pass)
                })
                .count() as i64,
        )
    }

    fn read_activity(
        package: &Package,
        id: &str,
        schedule: Schedule,
        row: Record<'_>,
    ) -> Option<Activity> {
        let constants = row.table("ConstData")?;
        let challenges = dictionary(row, "ChallengeDataMap", read_challenge)?;
        let rounds = dictionary(row, "RoundDataMap", read_round)?;
        let mut milestones = rows(row.list("MileStoneList")?)
            .map(|entry| read_milestone(package, entry?))
            .collect::<Option<Vec<_>>>()?;
        milestones.sort_by(|a, b| (a.points, &a.id).cmp(&(b.points, &b.id)));

        if challenges.is_empty()
            || milestones.is_empty()
            || challenges.values().any(|challenge| {
                challenge
                    .prerequisite
                    .as_ref()
                    .is_some_and(|id| !challenges.contains_key(id))
                    || challenge
                        .round_ids
                        .iter()
                        .any(|id| !rounds.contains_key(id))
            })
        {
            return None;
        }

        let max_slots = positive(constants, "MaxSlotCnt")?;
        let initial_slots = positive(constants, "InitSlotCnt")?;
        if initial_slots > max_slots {
            return None;
        }
        Some(Activity {
            id: id.to_owned(),
            start_ts: schedule.start,
            end_ts: schedule.end,
            reward_end_ts: schedule.reward_end,
            is_replicate: schedule.is_replicate,
            entry_requirement: name(constants, "UnlockLevelId")?,
            campaign_stage: name(constants, "CampaignStageId")?,
            campaign_enemy_count: positive(constants, "CampaignEnemyCnt")?,
            card_max_level: positive(constants, "CardMaxLevel")?,
            max_slots,
            offers: usize::try_from(positive(constants, "CardRefreshNum")?).ok()?,
            initial_slots,
            bonus_material: name(constants, "BonusMaterialId")?,
            challenges,
            rounds,
            tasks: dictionary(row, "TaskDataMap", read_task)?,
            cards: dictionary(row, "CardDataMap", read_card)?,
            ratings: dictionary(row, "MaterialDataMap", |material| {
                positive(material, "MaterialRating")
            })?,
            milestones,
        })
    }

    fn read_challenge(row: Record<'_>) -> Option<Challenge> {
        let round_ids = identifiers(row.list("RoundIdList")?)?;
        let pass_round = positive(row, "PassRound")?;
        if usize::try_from(pass_round).ok()? > round_ids.len() {
            return None;
        }
        Some(Challenge {
            open_time: positive(row, "OpenTime")?,
            prerequisite: name(row, "PreposedChallengeId"),
            pass_round,
            first_clear_points: positive(row, "PassRoundScore")?,
            round_ids,
        })
    }

    fn read_round(row: Record<'_>) -> Option<Round> {
        let materials = match row.list("FixedMaterialList") {
            Some(list) => rows(list)
                .map(|entry| {
                    let entry = entry?;
                    Some((name(entry, "Key")?, entry.i64_or_zero("Value")))
                })
                .collect::<Option<_>>()?,
            None => BTreeMap::new(),
        };
        Some(Round {
            target: positive(row, "RoundPassRating")?,
            random_material: row.bool("IsMaterialRandom").unwrap_or_default(),
            materials,
            pass_coins: row.i64_or_zero("PassRoundCoin"),
        })
    }

    fn read_task(row: Record<'_>) -> Option<Task> {
        Some(Task {
            material: name(row, "MaterialId")?,
            amount: positive(row, "MaterialNum")?,
            coins: positive(row, "PassTaskCoin")?,
        })
    }

    fn read_card(row: Record<'_>) -> Option<Card> {
        let levels = rows(row.list("LevelDataList")?)
            .map(|level| {
                let level = level?;
                let recipe = Recipe {
                    inputs: read_material_counts(level.list("InputMaterialList")?)?,
                    outputs: read_material_counts(level.list("OutputMaterialList")?)?,
                };
                Some((positive(level, "CardLevel")?, recipe))
            })
            .collect::<Option<_>>()?;
        Some(Card {
            rank: positive(row, "Rank")?,
            levels,
        })
    }

    fn read_material_counts(list: List<'_>) -> Option<BTreeMap<String, i64>> {
        rows(list)
            .map(|entry| {
                let entry = entry?;
                Some((name(entry, "MaterialId")?, positive(entry, "Count")?))
            })
            .collect()
    }

    fn read_milestone(package: &Package, row: Record<'_>) -> Option<Milestone> {
        let reward = RewardBundle::from_record(package, row.table("RewardItem")?);
        if reward.id.is_empty() || reward.count <= 0 {
            return None;
        }
        Some(Milestone {
            id: name(row, "MileStoneId")?,
            points: positive(row, "NeedPointCnt")?,
            reward,
        })
    }

    fn dictionary<'a, T>(
        row: Record<'a>,
        field: &str,
        read: impl Fn(Record<'a>) -> Option<T>,
    ) -> Option<BTreeMap<String, T>> {
        pairs(row.list(field)?)
            .map(|entry| {
                let (key, value) = entry?;
                Some((key.to_owned(), read(value)?))
            })
            .collect()
    }

    fn name(row: Record<'_>, field: &str) -> Option<String> {
        row.nonempty_str(field).map(str::to_owned)
    }

    fn invalid_content(id: &str) -> RuleError {
        RuleError::internal(format!("宝石铭刻配置无效：{id}"))
    }
}

pub mod stages {
    use std::collections::BTreeMap;

    use dtnext_data::Package;
    use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
    use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_ROOT_CLASS, RETRO_STAGE_LIST, RETRO_TABLE};
    use dtnext_state::PlayerState;

    use crate::activities::shared::{
        window::validated_times,
        tables::{detail_entries, dictionary, verified_basic},
    };

    use super::super::content::ACTIVITY_TYPE;

    #[derive(Default)]
    struct StageWindows(BTreeMap<String, ZoneWindows>);

    struct ZoneWindows {
        source_edition: String,
        variants: Vec<Window>,
    }

    struct Window {
        id: String,
        from: i64,
        through: i64,
    }

    struct Edition<'a> {
        id: &'a str,
        anchor: &'a str,
        from: i64,
        through: i64,
        zones: Vec<&'a str>,
    }

    impl StageWindows {
        fn compile(package: &Package) -> Self {
            let editions: Vec<_> = detail_entries(package, "TypeAct35SideData")
                .filter_map(|(id, row)| {
                    let (from, through, _) = validated_times(verified_basic(package, id, ACTIVITY_TYPE)?)?;
                    let anchor = row.table("ConstData")?.str("UnlockLevelId")?;
                    let zones = dictionary(row, "ZoneAdditionDataMap")
                        .filter(|(id, row)| row.str("ZoneId") == Some(*id))
                        .map(|(id, _)| id)
                        .collect();
                    Some(Edition { id, anchor, from, through, zones })
                })
                .collect();
            let mut result = BTreeMap::new();
            for source in &editions {
                for zone in &source.zones {
                    let Some(suffix) = zone.strip_prefix(source.id) else {
                        continue;
                    };
                    let variants = editions
                        .iter()
                        // Editions must share the same official entry stage and declare
                        // the counterpart zone in their own content data.
                        .filter(|edition| edition.anchor == source.anchor)
                        .filter_map(|edition| {
                            let id = format!("{}{}", edition.id, suffix);
                            if !edition.zones.contains(&id.as_str()) {
                                return None;
                            }
                            let window = package.record("zone_table", "ZoneValidInfo", &id)?;
                            let from = edition.from.max(window.i64("StartTs")?);
                            let through = edition.through.min(window.i64("EndTs")?);
                            (from <= through).then_some(Window { id, from, through })
                        })
                        .collect();
                    result.insert((*zone).to_owned(), ZoneWindows {
                        source_edition: source.id.to_owned(),
                        variants,
                    });
                }
            }
            Self(result)
        }
    }

    fn linked_archive<'a>(
        package: &'a Package,
        stage: &str,
        source_edition: &str,
        now: i64,
    ) -> Option<&'a str> {
        let archived_zone = package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage)?.str("ZoneId")?;
        let root = package.root_record(RETRO_TABLE, RETRO_ROOT_CLASS)?;
        let mappings = root.list("ZoneToRetro")?;
        let id = mappings.records()
            .find(|entry| entry.str("Key") == Some(archived_zone))?
            .str("Value")?;
        let record = package.record(RETRO_TABLE, RETRO_ACT_LIST, id)?;
        let editions = record.list("LinkedActId")?;
        (record.i64("StartTime").is_some_and(|ts| ts > 0 && ts <= now)
            && (0..editions.len()).any(|i| editions.str(i) == Some(source_edition)))
            .then_some(id)
    }

    enum StageAccess<'a> {
        Event(String),
        Archive(&'a str),
        Closed,
    }

    fn stage_access<'a>(package: &'a Package, stage: &str, now: i64) -> Option<StageAccess<'a>> {
        let zone = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.str("ZoneId")?;
        let index = package.cached_projection(|| StageWindows::compile(package));
        let source = index.0.get(zone)?;
        if let Some(active) = source.variants.iter()
            .filter(|period| (period.from..=period.through).contains(&now))
            .max_by_key(|period| period.from)
        {
            return Some(StageAccess::Event(active.id.clone()));
        }
        Some(linked_archive(package, stage, &source.source_edition, now)
            .map_or(StageAccess::Closed, StageAccess::Archive))
    }

    pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
        stage_access(package, stage, now).map(|access| !matches!(access, StageAccess::Closed))
    }

    pub(crate) fn live_zone(package: &Package, stage: &str, now: i64) -> Option<String> {
        match stage_access(package, stage, now)? {
            StageAccess::Event(zone) => Some(zone),
            _ => None,
        }
    }

    pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
        matches!(stage_access(package, stage, now), Some(StageAccess::Archive(_)))
    }

    pub(crate) fn player_stage_open(
        state: &mut PlayerState,
        package: &Package,
        stage: &str,
        now: i64,
    ) -> bool {
        match stage_access(package, stage, now) {
            None | Some(StageAccess::Event(_)) => true,
            Some(StageAccess::Archive(retro)) => state.get(&["retro", "block", retro, "open"])
                .is_some_and(|open| open.as_bool() == Some(true) || open.as_i64() == Some(1)),
            Some(StageAccess::Closed) => false,
        }
    }
}
