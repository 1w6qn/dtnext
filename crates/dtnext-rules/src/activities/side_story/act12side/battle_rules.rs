//! Dossoles charm, stage data and mission hooks.

pub mod battle {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::stage::{COMPLETE_STATE, STAGES_CONTAINER, STAGE_TABLE};
    use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
    use dtnext_rules_core::stage::StandardBattleStage;
    use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
    use super::super::content::{ORIGINAL, RERUN, TYPE, constants};
    use super::super::{
        EXT, active_id, archive_open, archived, grant_tutorial_charm, initialize,
        read_list, stage_cleared, validate_squad,
    };

    /// Effective Dossoles zone for drop lookup. The current stage table reuses
    /// rerun zones even at the original event dates.
    pub(crate) fn effective_zone(package: &Package, stage_id: &str, now: i64) -> Option<String> {
        if !super::super::is_stage(stage_id) {
            return None;
        }
        if archived(package, now) {
            return package
                .record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)?
                .nonempty_str("ZoneId")
                .map(str::to_owned);
        }
        let id = active_id(package, now)?;
        let raw_zone = package
            .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)?
            .nonempty_str("ZoneId")?;
        let (namespace, suffix) = raw_zone.split_once('_')?;
        if !matches!(namespace, ORIGINAL | RERUN) {
            return None;
        }
        let base = stage_id.trim_end_matches("#f#");
        let suffix = if id == ORIGINAL && matches!(base, "act12side_s03" | "act12side_s04") {
            "zone2"
        } else {
            suffix
        };
        let zone = format!("{id}_{suffix}");
        let start = package
            .record("zone_table", "ZoneValidInfo", &zone)?
            .i64("StartTs")?;
        (now >= start).then_some(zone)
    }

    pub(crate) fn stage_available(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &StandardBattleStage,
    ) -> bool {
        if !super::super::is_stage(&stage.stage_id) {
            return true;
        }
        if archived(package, now) {
            return archive_open(state, package, now);
        }
        let id = some_or!(active_id(package, now), return false);
        if effective_zone(package, &stage.stage_id, now).is_none() {
            return false;
        }
        let base = stage.stage_id.trim_end_matches("#f#");
        if let Some(row) = constants(package, id) {
            if row.str("FogStageId") == Some(base) {
                return row.i64("FogUnlockTs").is_some_and(|start| now >= start)
                    && row
                        .str("FogUnlockStageId")
                        .is_some_and(|pre| stage_cleared(state, pre));
            }
        }
        match fog_config(package, base) {
            Some((_, row)) => {
                state.contains(&["dungeon", "stages", base])
                    || row.str("UnlockItemId").is_some_and(|key| {
                        state.inventory_count(key) >= row.i64("UnlockItemNum").unwrap_or(1)
                    })
            }
            None => true,
        }
    }

    pub(in super::super) fn fog_config<'a>(
        package: &'a Package,
        stage: &str,
    ) -> Option<(&'static str, dtnext_data::Record<'a>)> {
        let lock = match stage {
            "act12side_s01" | "act12side_lock01" => "act12side_lock01",
            "act12side_s02" | "act12side_lock02" => "act12side_lock02",
            "act12side_s03" | "act12side_lock03" => "act12side_lock03",
            "act12side_s04" | "act12side_lock04" => "act12side_lock04",
            _ => return None,
        };
        Some((lock, package.record(STAGE_TABLE, "StageFogInfo", lock)?))
    }

    pub(crate) fn battle_charms(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        is_replay: bool,
    ) -> Vec<String> {
        if !stage.starts_with("act12side_") {
            return Vec::new();
        }
        if let Some(tutorial) = active_id(package, now)
            .and_then(|id| constants(package, id))
            .filter(|row| row.str("CharmRepoUnlockStageId") == Some(stage))
            .and_then(|row| row.str("AutoGetCharmId"))
        {
            return vec![tutorial.to_owned()];
        }
        let charms = if is_replay {
            read_list(state, &[crate::ext::EXT, EXT, "replayCharms", stage])
        } else {
            read_list(state, &["charm", "squad"])
        };
        if validate_squad(state, package, &charms).is_ok() {
            charms
        } else {
            Vec::new()
        }
    }

    pub(crate) fn on_battle_start(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        practice: bool,
    ) -> RuleResult {
        if let Some(id) = active_id(package, now).filter(|_| !practice) {
            if constants(package, id).and_then(|row| row.str("CharmRepoUnlockStageId")) == Some(stage) {
                initialize(state, package, id)?;
                grant_tutorial_charm(state, package, now, id)?;
            }
        }
        Ok(())
    }

    pub(crate) fn on_battle(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        battle: &super::super::mission::Battle<'_>,
    ) -> RuleResult {
        let id = battle.activity_id;
        initialize(state, package, id)?;
        if battle.complete_state >= 2 && super::super::repo_unlocked(state, package, id) {
            grant_tutorial_charm(state, package, now, id)?;
        }
        if constants(package, id).and_then(|row| row.str("FogStageId")) == Some(battle.stage_id) {
            let path = ["activity", TYPE, id, "campaignCnt"];
            let best = state.get_i64_or_zero(&path)
                .max(battle.kills.clamp(0, 400));
            state.set_i64(&path, best)?;
        }
        super::super::mission::record_battle(state, package, battle)
    }

    pub(crate) fn adjust_drops(
        DropRound { package, stage, rank, .. }: DropRound<'_>,
        Drops { first, normal, .. }: &mut Drops,
        activity_id: Option<&str>,
    ) {
        if !super::super::is_stage(&stage.stage_id) { return; }
        let Some(edition) = activity_id else {
            first.retain(|reward| reward.item_type != "CHARM");
            normal.retain(|reward| reward.item_type != "CHARM");
            return;
        };
        if rank != COMPLETE_STATE { return; }
        let Some(info) = package.record(STAGE_TABLE, STAGES_CONTAINER, &stage.stage_id)
            .and_then(|row| row.table("StageDropInfo")) else { return };
        for row in info.records("DisplayDetailRewards") {
            let Some(id) = row.nonempty_str("Id") else { continue };
            let is_charm = row.enum_name("Type", ITEM_TYPE_ENUM) == Some("CHARM");
            if !is_charm || super::super::content::charm(package, id).is_none() { continue; }
            let first_clear = match row.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE) {
                Some("ONCE" | "COMPLETE") => true,
                Some("NORMAL") => false,
                _ => continue,
            };
            let target = if first_clear { &mut *first } else { &mut *normal };
            // Authored or already sampled quantities take precedence. In particular
            // a guaranteed token must not also be added from the joint sample.
            if target.iter().any(|reward| reward.id == id && reward.count > 0) { continue; }
            if let Some(count) = crate::battle::drop_patterns::fixed(
                package, edition, &stage.stage_id, rank, first_clear, id,
            ).filter(|count| *count > 0) {
                target.retain(|reward| reward.id != id);
                target.push(RewardBundle::new(id, count, "CHARM"));
            }
        }
    }

    pub(crate) fn record_replay_charms(
        state: &mut PlayerState,
        stage: &str,
        pending: &Value,
    ) -> RuleResult {
        if stage.starts_with("act12side_") {
            let charms = pending.get("act12Charms").filter(|value| value.is_array());
            if let Some(charms) = charms {
                crate::ext::ext_set(state, &[EXT, "replayCharms", stage], charms.clone())?;
            }
        }
        Ok(())
    }
}

pub mod content {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;

    pub(in super::super) const TYPE: &str = "TYPE_ACT12SIDE";
    pub(in super::super) const ORIGINAL: &str = "act12side";
    pub(in super::super) const RERUN: &str = "act12sre";
    pub(in super::super) const IDS: [&str; 2] = [ORIGINAL, RERUN];
    pub(in super::super) const MAIN_ENTRY: &str = "main_01-10";
    pub(in super::super) const CHARMS: &str = "charm_table";
    pub(in super::super) const CHARM_LIST: &str = "CharmList";

    pub(in super::super) struct Window<'a> {
        pub start: i64,
        pub end: i64,
        pub reward_end: i64,
        pub shop: &'a str,
    }

    pub(in super::super) fn window<'a>(package: &'a Package, id: &str) -> Option<Window<'a>> {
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

    pub(in super::super) fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        crate::activities::shared::tables::first_detail(package, "TypeAct12SideData", id)
    }

    pub(in super::super) fn constants<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        detail(package, id)?.table("ConstData")
    }

    pub(in super::super) fn photos<'a>(package: &'a Package, id: &str) -> impl Iterator<Item = Record<'a>> {
        detail(package, id)
            .and_then(|row| row.list("PhotoList"))
            .into_iter()
            .flat_map(|rows| rows.records())
            .filter_map(|row| row.table("Value"))
    }

    pub(in super::super) struct Milestone<'a> {
        pub id: &'a str,
        pub order: i64,
        pub points: i64,
        pub reward: RewardBundle,
    }

    pub(in super::super) fn milestones<'a>(package: &'a Package, id: &str) -> RuleResult<Vec<Milestone<'a>>> {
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

    pub(in super::super) fn charm<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        package.record(CHARMS, CHARM_LIST, id)
    }

    pub(in super::super) fn price(row: Record<'_>, edition: &str) -> Option<i64> {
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

    pub(in super::super) fn repeat_reward(package: &Package, item_id: &str, count: i64) -> Option<RewardBundle> {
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
}

pub mod mission {
    use std::collections::HashSet;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::mission::{activity_missions, MissionDef};
    use super::super::content;
    use dtnext_rules_core::mission::{advance_auto_activity_mission, complete_rewardless_activity_group};

    const ORIGINAL_POINTS: &str = "act12side_point_cmemomedal";
    const RERUN_POINTS: &str = "act12side_point_cmemomedal_rep_1";

    pub(crate) struct Battle<'a> {
        pub activity_id: &'a str,
        pub stage_id: &'a str,
        pub complete_state: i64,
        pub kills: i64,
        pub charms: &'a [String],
        pub stats: Option<&'a Value>,
    }

    impl Battle<'_> {
        fn matches_stage(&self, stages: &str) -> bool {
            stages.split('^').any(|stage| stage == self.stage_id)
        }

        fn completed(&self, stages: &str, grade: &str) -> Option<bool> {
            Some(self.matches_stage(stages) && self.complete_state >= grade.parse::<i64>().ok()?)
        }

        fn enemy_kills(&self, enemy_id: &str) -> i64 {
            self.stats
                .and_then(|stats| stats.get("enemyStats"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|row| {
                    let key = &row["Key"];
                    key["enemyId"].as_str() == Some(enemy_id)
                        && key["counterType"].as_str() == Some("HP_ZERO")
                })
                .filter_map(|row| stat_count(&row["Value"]))
                .fold(0, i64::saturating_add)
        }

        fn extra_count(&self, parts: &[&str]) -> Option<i64> {
            self.stats?
                .get("extraBattleInfo")?
                .as_object()?
                .iter()
                .filter(|(key, _)| parts.iter().all(|part| key.contains(part)))
                .try_fold(0i64, |total, (_, value)| {
                    Some(total.saturating_add(stat_count(value)?))
                })
        }

        fn matching_charms(&self, package: &Package, allowed: &str) -> usize {
            let mut seen = HashSet::new();
            self.charms
                .iter()
                .filter(|id| seen.insert(id.as_str()))
                .filter_map(|id| content::charm(package, id)?.i64("Rarity"))
                .filter(|rarity| {
                    allowed
                        .split('^')
                        .any(|value| value.parse::<i64>().ok() == Some(*rarity))
                })
                .count()
        }
    }

    fn stat_count(value: &Value) -> Option<i64> {
        value
            .as_i64()
            .or_else(|| value.as_str()?.parse::<i64>().ok())
            .filter(|count| *count >= 0)
    }

    fn battle_progress(
        meta: &MissionDef,
        package: &Package,
        battle: &Battle<'_>,
    ) -> Option<(i64, i64)> {
        match (meta.template.as_str(), meta.param.as_slice()) {
            ("CompleteAnyStage", [branch, stage, grade]) if branch == "0" => {
                Some((1, i64::from(battle.completed(stage, grade)?)))
            }
            ("CompleteStageAct", [branch, stages, target, grade]) if branch == "1" => Some((
                target.parse().ok()?,
                i64::from(battle.completed(stages, grade)?),
            )),
            ("CompleteStageCondition", [branch, grade, stage, id, key, threshold])
                if branch == "8" || branch == "9" =>
            {
                let threshold = threshold.parse::<i64>().ok()?;
                let reached = battle.completed(stage, grade)?
                    && battle.extra_count(&[id, key]).is_some_and(|count| {
                        if branch == "8" {
                            count >= threshold
                        } else {
                            count <= threshold
                        }
                    });
                Some((1, i64::from(reached)))
            }
            ("CompleteStageCondition", [branch, grade, stage, key, threshold]) if branch == "11" => {
                let threshold = threshold.parse::<i64>().ok()?;
                let reached = battle.completed(stage, grade)?
                    && battle
                        .extra_count(&[key])
                        .is_some_and(|count| count <= threshold);
                Some((1, i64::from(reached)))
            }
            ("StageWithCondition", [branch, stages, enemy, target]) if branch == "0" => {
                let killed = if battle.complete_state >= 2 && battle.matches_stage(stages) {
                    battle.enemy_kills(enemy)
                } else {
                    0
                };
                Some((target.parse().ok()?, killed))
            }
            ("CompleteStageWithCharm", [branch, grade, stage, allowed, minimum]) if branch == "0" => {
                let reached = battle.completed(stage, grade)?
                    && battle.matching_charms(package, allowed) >= minimum.parse::<usize>().ok()?;
                Some((1, i64::from(reached)))
            }
            ("StageWithEnemyKill", [branch, stages, minimum, grade]) if branch == "6" => {
                let reached =
                    battle.completed(stages, grade)? && battle.kills >= minimum.parse::<i64>().ok()?;
                Some((1, i64::from(reached)))
            }
            _ => None,
        }
    }

    fn add_points(state: &mut PlayerState, activity_id: &str, count: i64) -> RuleResult {
        let path = ["activity", content::TYPE, activity_id, "milestone", "point"];
        let current = state.get_i64_or_zero(&path).max(0);
        state.set_i64(&path, current.saturating_add(count))?;
        Ok(())
    }

    pub(crate) fn grant_activity_item(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
        let activity_id = match reward.id.as_str() {
            ORIGINAL_POINTS => content::ORIGINAL,
            RERUN_POINTS => content::RERUN,
            _ => return Ok(false),
        };
        add_points(state, activity_id, reward.count)?;
        Ok(true)
    }

    /// 调查手册达标即自动领取。纪念奖牌是荣誉陈列区点数，不能按背包物品发放。
    pub(crate) fn record_battle(
        state: &mut PlayerState,
        package: &Package,
        battle: &Battle<'_>,
    ) -> RuleResult {
        let point_id = match battle.activity_id {
            content::ORIGINAL => ORIGINAL_POINTS,
            content::RERUN => RERUN_POINTS,
            _ => return Ok(()),
        };
        let (group, missions) = some_or!(activity_missions(package, battle.activity_id), return Ok(()));
        let mut gained = 0i64;
        for meta in &missions {
            let Some((target, delta)) =
                battle_progress(meta, package, battle).filter(|(target, _)| *target > 0)
            else {
                continue;
            };
            let points = meta
                .rewards
                .iter()
                .filter(|reward| reward.id == point_id && reward.item_type == "ACTIVITY_ITEM")
                .map(|reward| reward.count)
                .fold(0, i64::saturating_add);
            if points > 0 && advance_auto_activity_mission(state, package, &group, meta, target, delta)?
            {
                gained = gained.saturating_add(points);
            }
        }
        if gained > 0 {
            add_points(state, battle.activity_id, gained)?;
        }
        complete_rewardless_activity_group(state, battle.activity_id, &group)
    }
}
