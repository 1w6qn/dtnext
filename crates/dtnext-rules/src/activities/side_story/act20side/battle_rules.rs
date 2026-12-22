//! Car-racing stage data and rewards, separate from competition and exhibition.

pub mod battle {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_data::Package;
    use dtnext_state::PlayerState;

    use crate::activities::shared::sidestory::battle as side_battle;

    use super::super::{active_id, coin, content, installed, ORIGINAL, RERUN};

    pub(in super::super) const FAVORED: [&str; 4] = [
        "char_1026_gvial2",
        "char_4055_bgsnow",
        "char_497_ctable",
        "char_4054_malist",
    ];

    pub(crate) use super::super::favor_bonus;

    pub(crate) fn configured_parts(
        state: &mut PlayerState,
        package: &Package,
        stage: &str,
        replay: bool,
    ) -> Vec<String> {
        let uses_car = content::car_data(package)
            .and_then(|row| row.list("CartStages"))
            .is_some_and(|stages| content::strings(stages).any(|id| id == stage));
        if !uses_car {
            return Vec::new();
        }
        if replay {
            if let Some(parts) = crate::ext::ext_get(state, &[super::super::EXT, "replayParts", stage]) {
                if let Ok(parts) = serde_json::from_value(parts) {
                    return parts;
                }
            }
        }
        state
            .get(&["car", "battleCar"])
            .as_ref()
            .map_or_else(Vec::new, installed)
    }

    pub(crate) fn adjust_drops(
        DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
        drops: &mut Drops,
    ) {
        if !stage.stage_id.starts_with("act20side_") { return; }
        side_battle::clear_currency(&mut drops.first, &mut drops.normal, |item| {
            [ORIGINAL, RERUN].into_iter().any(|id| coin(id) == Some(item))
        });
        let Some(edition) = active_id(package, started_at) else { return };
        let Some(item) = coin(edition) else { return };
        drops.authored_currency(package, edition, &stage.stage_id, rank, item);
    }
}

pub mod content {
    use dtnext_data::{List, Package, Record};

    use dtnext_rules_core::tables::ACTIVITY_TABLE as ACTIVITY;
    use crate::activities::shared::window::ActivityPeriod;
    pub(in super::super) use crate::activities::shared::tables::dictionary as dict;

    use super::super::{ORIGINAL, PERMANENT, RERUN, TYPE};


    pub(in super::super) fn activity_root(package: &Package) -> Option<Record<'_>> {
        package.root_record(ACTIVITY, "clz_Torappu_ActivityTable")
    }

    pub(in super::super) fn car_data(package: &Package) -> Option<Record<'_>> {
        activity_root(package)?.table("CarData")
    }

    pub(in super::super) fn car_constants(package: &Package) -> Option<Record<'_>> {
        car_data(package)?.table("ConstData")
    }

    pub(in super::super) fn strings(list: List<'_>) -> impl Iterator<Item = &str> {
        (0..list.len()).filter_map(move |index| list.str(index))
    }

    pub(in super::super) fn equipment(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
        car_data(package)
            .into_iter()
            .flat_map(|row| dict(row, "CarDict"))
    }

    pub(in super::super) fn slots<'a>(part: &Record<'a>) -> impl Iterator<Item = &'static str> + 'a {
        part.list("PosList").into_iter().flat_map(|list| {
            (0..list.len()).filter_map(move |i| {
                let slot = usize::try_from(list.i64(i)?).ok()?.checked_sub(1)?;
                super::super::SLOTS.get(slot).copied()
            })
        })
    }

    pub(in super::super) fn edition_row<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        if !matches!(id, ORIGINAL | RERUN) {
            return None;
        }
        let basic = package.record(ACTIVITY, "BasicInfo", id)?;
        (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?)? == TYPE).then_some(basic)
    }

    pub(in super::super) fn edition_open(package: &Package, id: &str, now: i64, rewards: bool) -> bool {
        let period = ActivityPeriod::from_rewards(rewards);
        edition_row(package, id).is_some_and(|row| period.contains_with_positive_start(row, now))
    }

    pub(in super::super) fn retro_open(package: &Package, now: i64) -> bool {
        crate::activities::shared::sidestory::archive_open(package, PERMANENT, now)
    }

    pub(in super::super) fn residents<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        crate::activities::shared::tables::detail_entries(package, "TypeAct20SideData")
            .find_map(|(key, row)| (key == id).then_some(row))
    }

    pub(in super::super) fn random_part(part: &Record<'_>) -> bool {
        part.bool("ObtainInRandom") == Some(true)
    }
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeSet;
    use crate::activities::missions::*;
    use crate::act20side::{active_id, stage_belongs, ORIGINAL, RERUN};

    pub(crate) enum Act20sideEvent<'a> {
        SeekAccessories(i64),
        ConfirmExhiCar(&'a [String]),
        ApprovalCar,
        PassStageWithCar {
            stage_id: &'a str,
            stars: i64,
            accessories: &'a [String],
        },
    }

    pub(crate) struct Act20sideBattle<'a> {
        pub stage_id: &'a str,
        pub stars: i64,
        pub kills: i64,
        pub clears: i64,
        pub extra_info: &'a Value,
        pub accessories: &'a [String],
    }

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, ORIGINAL | RERUN)
    }

    fn target(meta: &MissionDef) -> i64 {
        match meta.template.as_str() {
            "Act20sideSeekAccessories" | "Act20sideApprovalCar" => int_or(param_at(meta, 1), 0),
            "Act20sideGainAccessories" => int_or(param_at(meta, 2), 0),
            _ => target_of(meta),
        }
    }

    fn owned_count(state: &mut PlayerState, meta: &MissionDef) -> i64 {
        let ids: BTreeSet<_> = param_at(meta, 1)
            .split(';')
            .filter(|id| !id.is_empty())
            .collect();
        ids.into_iter()
            .filter(|id| {
                state.get_i64_or_zero(&["car", "accessories", id, "num"])
                    > 0
            })
            .count() as i64
    }

    pub(crate) fn refresh_claim(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(false);
        }
        let target = target(meta);
        if target <= 0 {
            return Ok(false);
        }
        let mut value = saved_value(state, meta);
        if meta.template == "Act20sideGainAccessories" && param_at(meta, 0) == "0" {
            value = value.max(owned_count(state, meta));
        }
        write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
    }

    pub(crate) fn refresh_act20side(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> RuleResult {
        if !is_edition(activity_id) {
            return Ok(());
        }
        let group = some_or!(activity_group(pkg, activity_id), return Ok(()));
        for meta in activity_definitions(pkg, activity_id, false) {
            refresh_claim(state, pkg, now, &meta, &group)?;
        }
        Ok(())
    }

    fn matches_loadout(allowed: &str, count: &str, accessories: &[String]) -> bool {
        let count = int_or(count, 0);
        // 液罐仓和扩展插槽可同时装备两个相同配件，按已装配槽位计件。
        count > 0
            && accessories
                .iter()
                .filter(|id| !id.is_empty() && allowed.split(';').any(|entry| entry == id.as_str()))
                .count() as i64
                >= count
    }

    fn pass_with_car(meta: &MissionDef, stage_id: &str, stars: i64, accessories: &[String]) -> bool {
        let [branch, min_stars, stage, allowed, count] = meta.param.as_slice() else {
            return false;
        };
        branch == "0"
            && stage == stage_id
            && stars >= int_or(min_stars, i64::MAX)
            && matches_loadout(allowed, count, accessories)
    }

    #[derive(Clone, Copy)]
    enum Advance {
        Best(i64),
        Add(i64),
    }

    impl Advance {
        fn apply(self, prior: i64) -> i64 {
            match self {
                Self::Best(value) => prior.max(value),
                Self::Add(value) => prior.saturating_add(value.max(0)),
            }
        }
    }

    fn car_advance(meta: &MissionDef, event: &Act20sideEvent<'_>) -> Option<Advance> {
        match (meta.template.as_str(), param_at(meta, 0), event) {
            ("Act20sideSeekAccessories", "0", Act20sideEvent::SeekAccessories(count)) => {
                Some(Advance::Add(*count))
            }
            ("Act20sideApprovalCar", "0", Act20sideEvent::ApprovalCar) => Some(Advance::Add(1)),
            ("Act20sideConfirmExhiCar", "0", Act20sideEvent::ConfirmExhiCar(accessories))
                if matches_loadout(param_at(meta, 1), param_at(meta, 2), accessories) =>
            {
                Some(Advance::Best(1))
            }
            (
                "Act20sidePassStageWithCar",
                "0",
                Act20sideEvent::PassStageWithCar {
                    stage_id,
                    stars,
                    accessories,
                },
            ) if pass_with_car(meta, stage_id, *stars, accessories) => Some(Advance::Best(1)),
            ("CompleteAnyStage", "0", Act20sideEvent::PassStageWithCar { stage_id, .. })
                if param_at(meta, 1) == *stage_id && param_at(meta, 2) == "1" =>
            {
                Some(Advance::Best(1))
            }
            _ => None,
        }
    }

    pub(crate) fn record_act20side(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
        event: Act20sideEvent<'_>,
    ) -> RuleResult {
        let is_pack_claim = matches!(event, Act20sideEvent::SeekAccessories(_));
        if !is_edition(activity_id) || (!is_pack_claim && active_id(pkg, now) != Some(activity_id)) {
            return Ok(());
        }
        let group = some_or!(activity_group(pkg, activity_id), return Ok(()));
        for meta in activity_definitions(pkg, activity_id, false) {
            if let Some(advance) = car_advance(&meta, &event) {
                if !is_pack_claim || activity_reward_window_open(state, pkg, now, &meta, &group) {
                    update_on_event(state, pkg, &group, &meta, advance)?;
                }
            }
        }
        Ok(())
    }

    fn battle_advance(meta: &MissionDef, battle: &Act20sideBattle<'_>) -> Option<Advance> {
        let stage_matches = param_at(meta, 1).split('^').any(|id| id == battle.stage_id);
        let minimum_stars = |index| int_or(param_at(meta, index), i64::MAX);
        match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") if stage_matches && battle.stars >= minimum_stars(2) => {
                Some(Advance::Best(1))
            }
            ("CompleteStageAct", "0") if stage_matches && battle.stars >= 2 => {
                Some(Advance::Add(battle.clears))
            }
            ("CompleteStageAct", "1") if stage_matches && battle.stars >= minimum_stars(3) => {
                Some(Advance::Add(battle.clears))
            }
            ("StageWithEnemyKill", "6") if stage_matches && battle.stars >= minimum_stars(3) => {
                Some(Advance::Best(battle.kills))
            }
            ("Act20sidePassStageWithCar", "0")
                if pass_with_car(meta, battle.stage_id, battle.stars, battle.accessories) =>
            {
                Some(Advance::Best(1))
            }
            ("CompleteStageSimpleAtLeastId" | "CompleteStageSimpleAtMostId", "0")
                if param_at(meta, 2) == battle.stage_id && battle.stars >= minimum_stars(1) =>
            {
                let key = format!("SIMPLE,{},{}", param_at(meta, 3), param_at(meta, 4));
                let count = battle
                    .extra_info
                    .get(&key)
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let limit = param_at(meta, 5).parse::<i64>().ok()?;
                let met = if meta.template == "CompleteStageSimpleAtLeastId" {
                    count >= limit
                } else {
                    count <= limit
                };
                met.then_some(Advance::Best(1))
            }
            _ => None,
        }
    }

    fn update_on_event(
        state: &mut PlayerState,
        pkg: &Package,
        group: &GroupDef,
        meta: &MissionDef,
        advance: Advance,
    ) -> RuleResult {
        if !mission_active(state, pkg, meta)
            || !group.mission_ids.contains(&meta.id)
            || !group_unlocked(state, group)
        {
            return Ok(());
        }
        let target = target(meta);
        let prior = saved_value(state, meta);
        let value = advance.apply(prior);
        if target > 0 && value > prior {
            write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
        }
        Ok(())
    }

    pub(crate) fn record_act20side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        battle: &Act20sideBattle<'_>,
    ) -> RuleResult {
        if !stage_belongs(battle.stage_id) {
            return Ok(());
        }
        let id = some_or!(active_id(pkg, started_at), return Ok(()));
        let group = some_or!(activity_group(pkg, id), return Ok(()));
        for meta in activity_definitions(pkg, id, false) {
            let advance = some_or!(battle_advance(&meta, battle), continue);
            update_on_event(state, pkg, &group, &meta, advance)?;
        }
        Ok(())
    }
}
