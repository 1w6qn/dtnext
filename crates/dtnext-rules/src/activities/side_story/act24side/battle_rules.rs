//! Hunt battle entry, hunt facts and the resulting rewards.

pub mod battle {
    use dtnext_rules_core::prelude::*;
    use dtnext_state::DungeonStageField;
    use dtnext_rules_core::stage::StandardBattleStage;
    use super::super::content::{self, RERUN, TYPE};
    use super::super::{entered, initialize, is_stage, meal_digested, unlocked_activity, COLLAB_SEQUEL, EXT};

    #[derive(Debug, Clone, Default)]
    pub struct BattleRewards {
        pub regular: Vec<GrantedItem>,
        pub first: Vec<GrantedItem>,
        pub meal: Vec<GrantedItem>,
        pub unlocked_tools: Vec<String>,
    }

    pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
        if !is_stage(stage) {
            return None;
        }
        Some(
            content::active(package, stage, now)
                .and_then(|id| content::stage_open(package, id, stage, now))
                .unwrap_or(false),
        )
    }

    pub(crate) fn stage_available(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &StandardBattleStage,
    ) -> bool {
        if !is_stage(&stage.stage_id) {
            return true;
        }
        let id = some_or!(content::active(package, &stage.stage_id, now), return false);
        entered(state)
            && state
                .get(&["activity", TYPE, id, "globalBan"])
                .is_none_or(|value| value.as_bool() != Some(true))
    }

    pub(crate) fn stage_item_unlocked(state: &mut PlayerState, package: &Package, stage: &str) -> bool {
        !stage.starts_with("act50side_")
            || content::stage_unlock_item(package, COLLAB_SEQUEL, stage).is_none_or(|item| {
                state.contains(&["activity", TYPE, COLLAB_SEQUEL, "unlockItemMap", item])
            })
    }

    pub fn check_battle_start(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        id: &str,
        stage: &str,
        replay: bool,
    ) -> RuleResult {
        if !is_stage(stage)
            || content::active(package, stage, now) != Some(id)
            || content::stage_open(package, id, stage, now) != Some(true)
        {
            return Err(RuleError::bad_request("关卡不属于当前开放的狩猎活动"));
        }
        let activity = unlocked_activity(state, package, id, now, false)?;
        if let Some(item) = activity.stage_unlock_items.get(stage) {
            RuleError::reject_if(!state.contains(&["activity", TYPE, id, "unlockItemMap", item]), "尚未获得关卡解锁道具")?;
        }
        if replay {
            let stored = state.get_str(&["dnExt", EXT, "replay", stage, "activityId"]);
            if state.get_i64_or_zero(&["dungeon", "stages", stage, "hasBattleReplay"])
                == 0
                || (rerun_invalidates_replay(id, stage) && stored.as_deref() != Some(id))
            {
                return Err(RuleError::bad_request("此关卡当前没有可用的代理记录"));
            }
        }
        Ok(())
    }

    pub fn prepare_battle(
        state: &mut PlayerState,
        package: &Package,
        id: &str,
        stage: &str,
        replay: bool,
    ) -> RuleResult {
        let activity = content::load(package, id)?;
        let tools: Vec<_> = if activity.cannot_use_tools.contains(stage) {
            Vec::new()
        } else if replay {
            crate::ext::ext_read(state, &[EXT, "replay", stage, "tools"])?.unwrap_or_default()
        } else {
            let mut equipped: Vec<_> = activity
                .tools
                .iter()
                .filter(|(&tool, _)| state.get_i64(&["activity", TYPE, id, "tool", tool]) == Some(2))
                .collect();
            equipped.sort_unstable_by_key(|(&tool, data)| (data.sort_id, tool));
            equipped
                .into_iter()
                .map(|(&tool, _)| tool.to_owned())
                .collect()
        };
        state.set_value(
            &["dnExt", "battle", "pendingBattle", "act24side"],
            json!({
                "activityId": id,
                "tools": tools,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn record_replay(state: &mut PlayerState, stage: &str, pending: &Value) -> RuleResult {
        if let Some(config) = pending.get("act24side") {
            state.set_value(&["dnExt", EXT, "replay", stage], config)?;
        }
        Ok(())
    }

    fn rerun_invalidates_replay(id: &str, stage: &str) -> bool {
        id == RERUN && (stage.starts_with("act24side_ex") || stage == "act24side_s01")
    }

    pub(in super::super) fn refresh_replays(state: &mut PlayerState, id: &str) -> RuleResult {
        if id != RERUN {
            return Ok(());
        }
        let marker = ["dnExt", EXT, id, "replayReset"];
        if state.get_i64(&marker) == Some(1) {
            return Ok(());
        }
        for stage in state
            .object_keys(&["dungeon", "stages"])
            .unwrap_or_default()
        {
            if rerun_invalidates_replay(id, &stage)
                && state.get_i64_or_zero(&["dungeon", "stages", &stage, "hasBattleReplay"])
                    > 0
                && state
                    .get_str(&["dnExt", EXT, "replay", &stage, "activityId"])
                    .as_deref()
                    != Some(id)
            {
                state.set_dungeon_stage(&stage, DungeonStageField::HasBattleReplay, 0)?;
            }
        }
        state.set_i64(&marker, 1)?;
        Ok(())
    }

    pub(crate) struct Battle<'a> {
        pub id: &'a str,
        pub battle_id: &'a str,
        pub runs: i64,
        pub started: i64,
        pub now: i64,
        pub stage: &'a str,
        pub rank: i64,
        pub first_clear: bool,
        pub enemy_stats: &'a Value,
        pub extra_info: &'a Value,
    }

    pub(crate) fn finish_battle(
        state: &mut PlayerState,
        package: &Package,
        battle: &Battle<'_>,
    ) -> RuleResult<BattleRewards> {
        let mut rewards = BattleRewards::default();
        if battle.rank < 2 {
            return Ok(rewards);
        }
        let activity = content::load(package, battle.id)?;
        rewards.unlocked_tools = activity
            .tools
            .iter()
            .filter(|(&tool, data)| {
                data.stage_id == Some(battle.stage)
                    && state.get_i64_or_zero(&["activity", TYPE, battle.id, "tool", tool])
                        == 0
            })
            .map(|(&tool, _)| tool.to_owned())
            .collect();
        let mut regular = Vec::new();
        let mut first = Vec::new();
        if let Some(info) = activity.stage_drops.get(battle.stage) {
            for round in 0..battle.runs {
                let extra;
                let key = if round == 0 {
                    battle.battle_id
                } else {
                    extra = format!("{}:multiple:{round}", battle.battle_id);
                    &extra
                };
                let (items, once) = super::super::drops::plan(
                    package, battle.id, *info, battle.stage, battle.started,
                    battle.rank, battle.first_clear && round == 0, Some(key),
                )?;
                regular.extend(items);
                first.extend(once);
            }
        }
        initialize(state, battle.id, &activity, battle.now)?;
        let mut meal = Vec::new();
        if !activity.cannot_use_tools.contains(battle.stage) && !meal_digested(state, battle.id) {
            if let Some(option) = state
                .get_str(&["activity", TYPE, battle.id, "meal", "id"])
                .and_then(|id| activity.meals.get(id.as_str()))
            {
                meal.push(option.reward.clone());
                state.set_value(
                    &["activity", TYPE, battle.id, "meal", "digested"],
                    json!(true),
                )?;
            }
        }
        rewards.regular = crate::grant_rewards(state, Some(package), battle.now, &regular)?;
        rewards.first = crate::grant_rewards(state, Some(package), battle.now, &first)?;
        rewards.meal = crate::grant_rewards(state, Some(package), battle.now, &meal)?;
        crate::activities::missions::record_act24side_battle(state, package, battle)?;
        Ok(rewards)
    }
}

pub mod drops {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::stage::COMPLETE_STATE;
    use crate::activities::shared::sidestory::battle::{configured_item, first_item, fixed_item};
    use super::super::content;

    pub(in super::super) fn plan(
        package: &Package, edition: &str, info: Record<'_>, stage: &str, started_at: i64,
        rank: i64, first: bool, battle_id: Option<&str>,
    ) -> RuleResult<(Vec<RewardBundle>, Vec<RewardBundle>)> {
        let mut regular = Vec::new();
        let mut sampled = Vec::new();
        let mut first_rewards = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let display = info.list("DisplayDetailRewards").or_internal("炼金奖励表缺少展示条目")?;
        for i in 0..display.len() {
            let row = display.table(i).or_internal("炼金奖励条目无效")?;
            let id = row.nonempty_str("Id").or_internal("炼金奖励缺少物品标识")?;
            let ty = row.enum_name("Type", dtnext_rules_core::reward::ITEM_TYPE_ENUM);
            let kind = row.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE);
            let (target, item) = match kind {
                Some("COMPLETE" | "ONCE") if first && rank == COMPLETE_STATE => (
                    &mut first_rewards,
                    first_item(package, info, id)
                        .or_else(|| configured_item(package, edition, stage, rank, true, id)),
                ),
                Some("COMPLETE" | "ONCE") => continue,
                Some("NORMAL") => (
                    &mut regular,
                    fixed_item(package, info, rank, id)
                        .or_else(|| configured_item(package, edition, stage, rank, false, id)),
                ),
                _ => return Err(RuleError::internal(format!("炼金奖励类别未经原包确认：{stage}/{id}"))),
            };
            if !seen.insert((kind, id)) { continue; }
            if kind == Some("NORMAL") && item.is_none() && ty == Some("ACTIVITY_ITEM") {
                // 通关评级共用展示表，逐局样本只覆盖三星。二星只发原包或目录明定的奖励。
                if rank == COMPLETE_STATE { sampled.push(id); }
                continue;
            }
            let item = item.filter(|item| ty == Some(item.item_type.as_str())).ok_or_else(||
                RuleError::internal(format!("缺少已核实的 {rank} 星炼金奖励数量或完整权重：{edition}/{stage}/{id}")))?;
            if item.count > 0 { target.push(item); }
        }
        regular.extend(crate::battle::drop_patterns::event_items(
            package, edition, stage, started_at, &sampled, battle_id,
        )?);
        Ok((regular, first_rewards))
    }

    pub(crate) fn require_battle_drops(package: &Package, stage: &str, started_at: i64, first: bool) -> RuleResult {
        if !super::super::is_stage(stage) { return Ok(()); }
        let Some(id) = content::active(package, stage, started_at) else { return Ok(()) };
        let activity = content::load(package, id)?;
        if let Some(info) = activity.stage_drops.get(stage) {
            plan(package, id, *info, stage, started_at, COMPLETE_STATE, first, None)?;
        }
        Ok(())
    }
}

pub mod hunt {
    use std::collections::BTreeMap;
    use dtnext_rules_core::prelude::*;
    use super::super::{content, COLLAB_SEQUEL, TYPE};

    pub(crate) fn record_encounters(
        state: &mut PlayerState,
        package: &Package,
        stats: &Value,
    ) -> RuleResult {
        let entries = content::hunt_entries(package, COLLAB_SEQUEL).or_internal("泡影苍霆猎人笔记配置无效")?;
        let base_enemy = |id: &str| {
            entries
                .get_key_value(id)
                .or_else(|| {
                    let (base, variant) = id.rsplit_once('_')?;
                    variant.parse::<u32>().ok()?;
                    entries.get_key_value(base)
                })
                .map(|(&key, _)| key)
        };

        let mut encounters = BTreeMap::<_, i64>::new();
        if let Some(enemy_list) = stats["enemyList"].as_object() {
            for enemy in enemy_list.keys().filter_map(|id| base_enemy(id)) {
                encounters.entry(enemy).or_default();
            }
        }
        for entry in stats["enemyStats"].array_items() {
            let key = &entry["Key"];
            let enemy = some_or!(key["enemyId"].as_str().and_then(base_enemy), continue);
            let killed = encounters.entry(enemy).or_default();
            if matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
                && key["isInvalidKilled"].as_bool() != Some(true)
                && key["isInvalidKilled"].i64_or_zero() == 0
            {
                let count = entry["Value"]
                    .as_i64()
                    .or_else(|| entry["Value"].as_str()?.parse().ok())
                    .unwrap_or_default()
                    .max(0);
                *killed = killed.saturating_add(count);
            }
        }

        for (enemy, killed) in encounters {
            let dex = ["dexNav", "enemy", "enemies", enemy];
            if !state.contains(&dex) {
                state.set_i64(&dex, 1)?;
            }
            if killed > 0 {
                let path = [
                    "activity",
                    TYPE,
                    COLLAB_SEQUEL,
                    "hunt",
                    "enemyKillCntStats",
                    enemy,
                ];
                let previous = state.get_i64_or_zero(&path);
                state.set_i64(&path, previous.saturating_add(killed))?;
            }
        }
        Ok(())
    }
}
