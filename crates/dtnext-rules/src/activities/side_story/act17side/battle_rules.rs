//! Deep-sea stage editions and their battle hooks.

pub mod battle {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use super::super::*;
    use crate::activities::shared::battle::GrantedBattle;
    use dtnext_rules_core::ext::{LAST_BATTLE, PENDING_BATTLE};
    use crate::ext::{ext_get, EXT};

    pub(crate) const PENDING_FIELD: &str = "deepSea";

    pub(crate) fn freeze(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        is_retro: bool,
        is_replay: bool,
    ) -> RuleResult<Option<Value>> {
        let group = some_or!(battle_group(state, package, now, stage, is_retro)?, return Ok(None));
        let tech = if is_replay {
            ext_get(state, &["battle", "deepSeaReplayTech", stage])
        } else {
            Some(json!(equipped(state, package, &group)?))
        };
        Ok(Some(json!({"group": group, "tech": tech})))
    }

    pub(crate) struct Setup<'a> {
        group: &'a str,
        pub(crate) tech: Option<Vec<String>>,
    }

    impl<'a> Setup<'a> {
        pub(crate) fn from_pending(pending: &'a Value) -> Option<Self> {
            let frozen = pending.get(PENDING_FIELD)?;
            Some(Self {
                group: frozen.get("group")?.as_str()?,
                tech: frozen.field_array("tech").map(|tech| {
                    tech.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                }),
            })
        }

        pub(crate) fn is_retro(&self) -> bool {
            self.group == RETRO
        }

        pub(crate) fn adjust_drops(&self, round: DropRound<'_>, drops: &mut Drops) {
            crate::activities::shared::sidestory::battle::clear_currency(
                &mut drops.first, &mut drops.normal, |id| compass_group(id).is_some(),
            );
            let compass = match self.group {
                ORIGINAL => ORIGINAL_COMPASS,
                REISSUE => REISSUE_COMPASS,
                _ => return,
            };
            drops.authored_currency(round.package, self.group, &round.stage.stage_id, round.rank, compass);
        }

        pub(crate) fn apply_favor(
            &self, state: &mut PlayerState, package: &Package, squad: &Value, gain: i64,
        ) -> RuleResult {
            if gain <= 0 {
                return Ok(());
            }
            let Some(cap) = dtnext_rules_core::character::load_max_favor(package) else { return Ok(()) };
            for inst in dtnext_rules_core::squad::squad_inst_ids(squad) {
                let inst = inst.to_string();
                let points = battle_favor(state, self.group, &inst, gain);
                dtnext_rules_core::favor::add_points(state, Some(package), &inst, points, Some(cap))?;
            }
            Ok(())
        }

        pub(crate) fn after_grant(
            &self,
            state: &mut PlayerState,
            package: &Package,
            battle: &GrantedBattle<'_>,
        ) -> RuleResult {
            if battle.rank < 2 {
                return Ok(());
            }
            let group = some_or!(Group::load(package, self.group)?, return Ok(()));
            if let Some(node) = group.stage_node(battle.stage) {
                if let Some(place) = group.nodes[node].str("PlaceId") {
                    advance(state, "places", place, DONE)?;
                }
                complete_node(state, node)?;
            }
            let compass_gain = battle
                .first_rewards
                .iter()
                .chain(battle.drop_rewards)
                .filter(|item| compass_group(&item.id) == Some(self.group))
                .map(|item| item.count)
                .sum();
            crate::activities::missions::on_deepsea_battle_finish(
                state,
                package,
                battle.now,
                &crate::activities::missions::DeepSeaBattleMissionCtx {
                    activity_id: group.id,
                    stage_id: battle.stage,
                    complete_state: battle.rank,
                    is_practice: false,
                    enemy_stats: &battle.stats["enemyStats"],
                    extra_info: &battle.stats["extraBattleInfo"],
                    tech_tree_ids: self.tech.as_deref().unwrap_or(&[]),
                    tech_recorded: self.tech.is_some(),
                    compass_gain,
                },
            )?;
            refresh_group(state, package, &group, battle.now)
        }
    }

    pub(crate) fn save_replay(state: &mut PlayerState, stage: &str, battle_id: &str) -> RuleResult {
        if !is_stage(stage) {
            return Ok(());
        }
        let tech = [PENDING_BATTLE, LAST_BATTLE].into_iter().find_map(|key| {
            (state.get_str(&[EXT, "battle", key, "battleId"]).as_deref() == Some(battle_id))
                .then(|| ext_get(state, &["battle", key, PENDING_FIELD]))
                .flatten()
                .and_then(|facts| facts.get("tech").cloned())
        });
        let path = &[EXT, "battle", "deepSeaReplayTech", stage];
        if let Some(tech) = tech.filter(Value::is_array) {
            state.set_value(path, tech)?;
        } else {
            state.remove_value(path)?;
        }
        Ok(())
    }

    fn battle_group(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        is_retro: bool,
    ) -> RuleResult<Option<String>> {
        let group = some_or!(current_group(state, package, now)?, return Ok(None));
        if is_retro && group.id != RETRO || !group.is_stage_open(package, stage, now) {
            return Ok(None);
        }
        let node = some_or!(group.stage_node(stage), return Ok(None));
        let place = some_or!(group.nodes[node].str("PlaceId"), return Ok(None));
        let zone = place_zone(&group, place)?;
        let ready = zone_ready(state, &group, package, now, zone)
            && (stage_cleared(state, stage)
                || (step(state, "places", place) == DONE
                    && node_unlockable(state, &group, node, group.nodes[node])));
        Ok(ready.then(|| group.id.to_owned()))
    }

    fn equipped(state: &mut PlayerState, package: &Package, group_id: &str) -> RuleResult<Vec<String>> {
        let group = some_or!(Group::load(package, group_id)?, return Ok(Vec::new()));
        Ok(group
            .tech_trees
            .keys()
            .copied()
            .filter_map(|tech| {
                let branch = state.get_str(&[SAVE, "techTrees", tech, "branch"])?;
                (state.get_i64(&[SAVE, "techTrees", tech, "state"]) == Some(DONE)
                    && group
                        .branches
                        .get(branch.as_str())
                        .and_then(|row| row.str("TechTreeId"))
                        == Some(tech))
                .then(|| tech.to_owned())
            })
            .collect())
    }

    fn battle_favor(state: &mut PlayerState, group: &str, inst: &str, base: i64) -> f64 {
        let boosted = matches!(group, ORIGINAL | REISSUE)
            && state
                .get_str(&["troop", "chars", inst, "charId"])
                .is_some_and(|id| FAVOR_BONUS_CHARS.contains(&id.as_str()));
        base as f64 * if boosted { 1.5 } else { 1.0 }
    }
}

pub mod content {
    use std::collections::BTreeMap;
    use dtnext_rules_core::prelude::*;
    use dtnext_data::List;
    use dtnext_rules_core::tables::{RETRO_ROOT_CLASS, RETRO_TABLE, ACTIVITY_TABLE, ACTIVITY_CLASS};

    const DETAIL_FIELD: &str = "TypeAct17sideData";
    const ACTIVITY_TYPE_ID: i64 = 13;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in super::super) enum Source {
        Activity {
            start: i64,
            end: i64,
            reward_end: i64,
        },
        Retro {
            start: i64,
        },
    }

    type Records<'a> = BTreeMap<&'a str, Record<'a>>;

    pub(in super::super) fn treasure_rows<'a>(package: &'a Package, period: &str) -> Option<Records<'a>> {
        let (_, detail, _) = details(package).find(|(id, _, _)| *id == period)?;
        map(detail, "TreasureNodeDataMap", "NodeId")
    }

    pub(in super::super) struct Group<'a> {
        pub id: &'a str,
        pub source: Source,
        pub places: Records<'a>,
        pub nodes: Records<'a>,
        pub landmarks: Records<'a>,
        pub stories: Records<'a>,
        pub battles: Records<'a>,
        pub treasures: Records<'a>,
        pub event_nodes: Records<'a>,
        pub tech_nodes: Records<'a>,
        pub choices: Records<'a>,
        pub events: Records<'a>,
        pub tech_trees: Records<'a>,
        pub branches: Records<'a>,
        pub zones: Records<'a>,
        pub archives: Records<'a>,
        pub mainline: Records<'a>,
        pub tech_tree_unlock_event: &'a str,
        stage_nodes: BTreeMap<&'a str, &'a str>,
        missions: Records<'a>,
    }

    impl<'a> Group<'a> {
        pub fn load(package: &'a Package, id: &str) -> RuleResult<Option<Self>> {
            let invalid = || RuleError::internal(format!("愚人号内容配置无效：{id}"));
            let (id, detail, retro) = some_or!(details(package).find(|(key, _, _)| *key == id), return Ok(None));
            let (source, mission_group_id) = if retro {
                let row = package
                    .record(RETRO_TABLE, "RetroActList", id)
                    .filter(|row| row.i64("CustomActType") == Some(ACTIVITY_TYPE_ID))
                    .ok_or_else(invalid)?;
                let start = row
                    .i64("StartTime")
                    .filter(|&start| start > 0)
                    .ok_or_else(invalid)?;
                (
                    Source::Retro { start },
                    row.str("CustomActId").ok_or_else(invalid)?,
                )
            } else {
                let row = package
                    .record(ACTIVITY_TABLE, "BasicInfo", id)
                    .filter(|row| row.i64("Type") == Some(ACTIVITY_TYPE_ID))
                    .ok_or_else(invalid)?;
                let (start, end, reward_end) =
                    crate::activities::shared::window::validated_times(row).ok_or_else(invalid)?;
                (
                    Source::Activity {
                        start,
                        end,
                        reward_end,
                    },
                    id,
                )
            };
            read_group(id, source, detail, package, mission_group_id)
                .map(Some)
                .ok_or_else(invalid)
        }

        pub fn stage_node(&self, stage_id: &str) -> Option<&'a str> {
            self.stage_nodes.get(stage_id).copied()
        }

        pub fn mission(&self, mission_id: &str) -> Option<Record<'a>> {
            self.missions.get(mission_id).copied()
        }

        pub fn zone_open(&self, package: &Package, zone_id: &str, now: i64) -> bool {
            self.zones.contains_key(zone_id)
                && match self.source {
                    Source::Activity { start, end, .. } => {
                        (start..=end).contains(&now)
                            && package
                                .record("zone_table", "ZoneValidInfo", zone_id)
                                .is_some_and(|row| window_open(row, now))
                    }
                    Source::Retro { start } => now >= start,
                }
        }

        pub fn is_stage_open(&self, package: &Package, stage_id: &str, now: i64) -> bool {
            let zone_id = self
                .stage_node(stage_id)
                .and_then(|node| self.nodes.get(node)?.str("PlaceId"))
                .and_then(|place| self.places.get(place)?.str("ZoneId"));
            let zone_id = some_or!(zone_id, return false);
            if !self.zone_open(package, zone_id, now) {
                return false;
            }
            let (table, stages) = stage_container(self.source);
            let Some(stage_zone) = package
                .record(table, stages, stage_id)
                .and_then(|row| row.str("ZoneId"))
            else {
                return false;
            };
            // 原版和复刻共用 stageId。现行关卡表只保留复刻区及其日程，原版使用自身区的日期。
            if matches!(self.source, Source::Activity { .. }) && stage_zone != zone_id {
                return true;
            }
            package
                .record(table, "StageValidInfo", stage_id)
                .is_some_and(|row| window_open(row, now))
        }
    }

    fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>, bool)> {
        let activity = activity_root(package).and_then(|row| row.table("Activity"));
        let retro = package
            .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
            .and_then(|row| row.table("CustomData"));
        [(activity, false), (retro, true)]
            .into_iter()
            .flat_map(|(row, retro)| {
                row.and_then(|row| row.list(DETAIL_FIELD))
                    .into_iter()
                    .flat_map(List::records)
                    .filter_map(move |row| Some((row.str("Key")?, row.table("Value")?, retro)))
            })
    }

    fn activity_root(package: &Package) -> Option<Record<'_>> {
        package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
    }

    fn map<'a>(detail: Record<'a>, field: &str, id_field: &str) -> Option<Records<'a>> {
        let list = detail.list(field)?;
        let mut out = BTreeMap::new();
        for index in 0..list.len() {
            let entry = list.table(index)?;
            let id = entry.str("Key")?;
            let value = entry.table("Value")?;
            if id.is_empty() || value.str(id_field) != Some(id) || out.insert(id, value).is_some() {
                return None;
            }
        }
        Some(out)
    }

    fn read_group<'a>(
        id: &'a str,
        source: Source,
        detail: Record<'a>,
        package: &'a Package,
        mission_group_id: &str,
    ) -> Option<Group<'a>> {
        let zone_rows = detail.list("ZoneDataList")?;
        let mut zones = BTreeMap::new();
        for index in 0..zone_rows.len() {
            let zone = zone_rows.table(index)?;
            let zone_id = zone.str("ZoneId")?;
            if zone_id.is_empty() || zones.insert(zone_id, zone).is_some() {
                return None;
            }
        }

        let places = map(detail, "PlaceDataMap", "PlaceId")?;
        let nodes = map(detail, "NodeInfoDataMap", "NodeId")?;
        let battles = map(detail, "BattleNodeDataMap", "NodeId")?;
        let (stage_table, stage_field) = stage_container(source);
        let mut stage_nodes = BTreeMap::new();
        for (&node_id, row) in &battles {
            let place = nodes.get(node_id)?.str("PlaceId")?;
            zones.get(places.get(place)?.str("ZoneId")?)?;
            let stage = row.str("StageId")?;
            if stage.is_empty() || stage_nodes.insert(stage, node_id).is_some() {
                return None;
            }
            if let Some(hard) = package
                .record(stage_table, stage_field, stage)
                .and_then(|row| row.str("HardStagedId"))
                .filter(|hard| !hard.is_empty())
            {
                let hard_row = package.record(stage_table, stage_field, hard)?;
                if hard_row.str("StageId") != Some(hard) || stage_nodes.insert(hard, node_id).is_some()
                {
                    return None;
                }
            }
        }

        Some(Group {
            id,
            source,
            places,
            nodes,
            landmarks: map(detail, "LandmarkNodeDataMap", "NodeId")?,
            stories: map(detail, "StoryNodeDataMap", "NodeId")?,
            battles,
            treasures: map(detail, "TreasureNodeDataMap", "NodeId")?,
            event_nodes: map(detail, "EventNodeDataMap", "NodeId")?,
            tech_nodes: map(detail, "TechNodeDataMap", "NodeId")?,
            choices: map(detail, "ChoiceNodeDataMap", "NodeId")?,
            events: map(detail, "EventDataMap", "EventId")?,
            tech_trees: map(detail, "TechTreeDataMap", "TechTreeId")?,
            branches: map(detail, "TechTreeBranchDataMap", "TechTreeBranchId")?,
            zones,
            archives: map(detail, "ArchiveItemUnlockDataMap", "ItemId")?,
            mainline: map(detail, "MainlineDataMap", "MainlineId")?,
            tech_tree_unlock_event: detail.table("ConstData")?.str("TechTreeUnlockEventId")?,
            stage_nodes,
            missions: mission_rows(package, mission_group_id)?,
        })
    }

    fn stage_container(source: Source) -> (&'static str, &'static str) {
        match source {
            Source::Activity { .. } => ("stage_table", "Stages"),
            Source::Retro { .. } => (RETRO_TABLE, "StageList"),
        }
    }

    fn mission_rows<'a>(package: &'a Package, group_id: &str) -> Option<Records<'a>> {
        let group = package.record(ACTIVITY_TABLE, "MissionGroup", group_id)?;
        let ids = group.list("MissionIds")?;
        let mut missions = BTreeMap::new();
        for index in 0..ids.len() {
            let id = ids.str(index)?;
            let mission = package.record(ACTIVITY_TABLE, "MissionData", id)?;
            if mission.str("MissionGroup") != Some(group_id) || missions.insert(id, mission).is_some() {
                return None;
            }
        }
        Some(missions)
    }

    fn window_open(row: Record<'_>, now: i64) -> bool {
        let start = row.i64_or_zero("StartTs");
        let end = row.i64_or_zero("EndTs");
        start > 0 && now >= start && (end <= 0 || now <= end)
    }
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_TABLE};
    use crate::activities::missions::*;

    const DEEPSEA_ORIGINAL: &str = "act17side";
    const DEEPSEA_RERUN: &str = "act17sre";
    const DEEPSEA_RETRO: &str = "permanent_sub_4_Stultifera_Navis";
    const DEEPSEA_COMPASS: &str = "act17side_token_compass";

    pub(crate) struct DeepSeaBattleMissionCtx<'a> {
        pub activity_id: &'a str,
        pub stage_id: &'a str,
        pub complete_state: i64,
        pub is_practice: bool,
        pub enemy_stats: &'a Value,
        pub extra_info: &'a Value,
        pub tech_tree_ids: &'a [String],
        pub tech_recorded: bool,
        pub compass_gain: i64,
    }

    fn deepsea_mission_group(activity_id: &str) -> Option<&'static str> {
        match activity_id {
            DEEPSEA_ORIGINAL | DEEPSEA_RETRO => Some(DEEPSEA_ORIGINAL),
            DEEPSEA_RERUN => Some(DEEPSEA_RERUN),
            _ => None,
        }
    }

    fn deepsea_mission_target(meta: &MissionDef) -> Option<i64> {
        let param = |index| param_at(meta, index);
        match (meta.template.as_str(), param(0)) {
            ("CompleteAnyStage", "0")
            | ("CompleteStageWithTechTree", "0")
            | ("CompleteStageCondition", "8" | "10" | "11" | "14" | "15") => Some(1),
            ("CompleteStageAct", "0" | "1") | ("ActivityCoinGain", "0") => param(2).parse().ok(),
            ("StageWithCondition", "0") => param(3).parse().ok(),
            _ => None,
        }
        .filter(|target| *target > 0)
    }

    /// 首开与复刻使用各自的任务 id；插曲地图的宝箱继续引用首开的任务。
    pub(crate) fn deepsea_mission_ready(
        state: &mut PlayerState,
        pkg: &Package,
        activity_id: &str,
        mission_id: &str,
    ) -> bool {
        let group_id = some_or!(deepsea_mission_group(activity_id), return false);
        let meta = some_or!(activity_mission(pkg, mission_id), return false);
        if meta.mission_group != group_id || !conditions_met(state, pkg, &meta) {
            return false;
        }
        state_of(state, &meta.ty, mission_id) == MISSION_STATE_CLAIMED
            || progress_full(state, &meta)
            || (meta.template == "CompleteAnyStage" && stage_progress(state, &meta) >= 1)
    }

    fn update_deepsea_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
        mut advance: impl FnMut(&MissionDef) -> i64,
    ) -> RuleResult<usize> {
        let group_id = some_or!(deepsea_mission_group(activity_id), return Ok(0));
        let in_window = if activity_id == DEEPSEA_RETRO {
            pkg.record(RETRO_TABLE, RETRO_ACT_LIST, activity_id)
                .and_then(|act| act.i64("StartTime"))
                .is_some_and(|start| start >= 0 && now >= start)
        } else {
            pkg.record(ACTIVITY_TABLE, "BasicInfo", activity_id)
                .is_some_and(|act| {
                    matches!((act.i64("StartTime"), act.i64("EndTime")),
                        (Some(start), Some(end)) if start >= 0 && start <= now && now <= end)
                })
        };
        if !in_window {
            return Ok(0);
        }
        let group = some_or!(activity_group(pkg, group_id), return Ok(0));
        if !group_unlocked(state, &group) {
            return Ok(0);
        }
        let mut touched = 0;
        for row in group_mission_rows(pkg, group_id) {
            let id = some_or!(row.str("Id"), continue);
            if !group.mission_ids.iter().any(|mission_id| mission_id == id)
                || state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED
            {
                continue;
            }
            let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            if (activity_id == DEEPSEA_RETRO && meta.template == "ActivityCoinGain")
                || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let target = some_or!(deepsea_mission_target(&meta), continue);
            let current = saved_value(state, &meta);
            let value = if meta.template == "CompleteAnyStage" {
                current.max(stage_progress(state, &meta))
            } else {
                current.saturating_add(advance(&meta))
            };
            touched += usize::from(write_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?);
        }
        Ok(touched)
    }

    pub(crate) fn refresh_deepsea_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> RuleResult<usize> {
        update_deepsea_missions(state, pkg, now, activity_id, |_| 0)
    }

    fn deepsea_coin_progress(meta: &MissionDef, activity_id: &str, item_id: &str, count: i64) -> i64 {
        if meta.template == "ActivityCoinGain"
            && param_at(meta, 0) == "0"
            && param_at(meta, 1) == activity_id
            && param_at(meta, 3) == item_id
        {
            return count.max(0);
        }
        0
    }

    pub(crate) fn on_deepsea_coin_gain(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
        item_id: &str,
        count: i64,
    ) -> RuleResult<usize> {
        if activity_id != DEEPSEA_ORIGINAL || count <= 0 || item_id != DEEPSEA_COMPASS {
            return Ok(0);
        }
        update_deepsea_missions(state, pkg, now, activity_id, |meta| {
            deepsea_coin_progress(meta, activity_id, item_id, count)
        })
    }

    pub(in crate::activities) fn activity_stage_condition(meta: &MissionDef, extra_info: &Value) -> bool {
        let info = some_or!(extra_info.as_object(), return false);
        let param = |index| param_at(meta, index);
        let limit = |index| param(index).parse::<i64>().ok().filter(|value| *value >= 0);
        let sum_matching = |stat: &str| {
            info.iter()
                .filter(|(key, _)| key.contains(stat))
                .map(|(_, value)| battle_stat_count(value))
                .fold(0i64, i64::saturating_add)
        };
        match param(0) {
            "8" => limit(5).is_some_and(|need| {
                info.iter().any(|(key, value)| {
                    key.contains(param(3))
                        && key.contains(param(4))
                        && battle_stat_count(value) >= need
                })
            }),
            "10" => limit(4).is_some_and(|need| sum_matching(param(3)) >= need),
            "11" => limit(4).is_some_and(|max| sum_matching(param(3)) <= max),
            "14" => limit(3).is_some_and(|need| {
                info.keys().filter(|key| key.contains(param(4))).count() >= need as usize
            }),
            "15" => limit(3).is_some_and(|max| sum_matching(param(4)) <= max),
            _ => false,
        }
    }

    fn deepsea_battle_progress(meta: &MissionDef, ctx: &DeepSeaBattleMissionCtx<'_>) -> i64 {
        let param = |index| param_at(meta, index);
        let reaches = |index| param(index).parse().is_ok_and(|gate: i64| ctx.complete_state >= gate);
        let stage_matches = |index| param(index).split('^').any(|stage| stage == ctx.stage_id);
        match (meta.template.as_str(), param(0)) {
            ("CompleteStageAct", "0") => i64::from(stage_matches(1)),
            ("CompleteStageAct", "1") => i64::from(stage_matches(1) && reaches(3)),
            ("StageWithCondition", "0") if stage_matches(1) => ctx
                .enemy_stats.array_items()
                .filter(|row| {
                    let key = &row["Key"];
                    key["enemyId"].as_str() == Some(param(2))
                        && key["counterType"].as_str() == Some("HP_ZERO")
                })
                .map(|row| battle_stat_count(&row["Value"]))
                .fold(0i64, i64::saturating_add),
            ("CompleteStageCondition", _) if stage_matches(2) && reaches(1) => {
                i64::from(activity_stage_condition(meta, ctx.extra_info))
            }
            ("CompleteStageWithTechTree", "0") if ctx.tech_recorded && stage_matches(2) && reaches(1) => {
                let equipped = param(3)
                    .split(';')
                    .filter(|tech| ctx.tech_tree_ids.iter().any(|id| id.as_str() == *tech))
                    .count();
                i64::from(param(4).parse().is_ok_and(|max: usize| equipped <= max))
            }
            ("ActivityCoinGain", "0") => {
                deepsea_coin_progress(meta, ctx.activity_id, DEEPSEA_COMPASS, ctx.compass_gain)
            }
            _ => 0,
        }
    }

    pub(crate) fn on_deepsea_battle_finish(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        ctx: &DeepSeaBattleMissionCtx<'_>,
    ) -> RuleResult<usize> {
        if ctx.is_practice || ctx.complete_state < 2 {
            return Ok(0);
        }
        update_deepsea_missions(state, pkg, now, ctx.activity_id, |meta| {
            deepsea_battle_progress(meta, ctx)
        })
    }
}
