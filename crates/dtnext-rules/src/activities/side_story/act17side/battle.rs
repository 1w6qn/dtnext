use super::*;
use dtnext_rules_core::stage::{COMPLETE_STATE, StandardBattleStage};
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
) -> Result<Option<Value>, RuleError> {
    let Some(group) = battle_group(state, package, now, stage, is_retro)? else {
        return Ok(None);
    };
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
            tech: frozen.get("tech").and_then(Value::as_array).map(|tech| {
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

    pub(crate) fn adjust_drops(
        &self,
        stage: &StandardBattleStage,
        rank: i64,
        first: &mut [RewardBundle],
        normal: &mut [RewardBundle],
    ) {
        let compass = if self.group == ORIGINAL {
            ORIGINAL_COMPASS
        } else {
            REISSUE_COMPASS
        };
        for bundle in first
            .iter_mut()
            .filter(|item| compass_group(&item.id).is_some())
        {
            bundle.id = compass.to_owned();
            bundle.count = first_compass(&stage.stage_id, stage.ap_cost);
        }
        for bundle in normal
            .iter_mut()
            .filter(|item| compass_group(&item.id).is_some())
        {
            bundle.id = compass.to_owned();
            bundle.count = if rank == COMPLETE_STATE {
                stage.ap_cost
            } else {
                stage.ap_cost / 2
            };
        }
    }

    pub(crate) fn apply_favor(
        &self, state: &mut PlayerState, package: &Package, squad: &Value, gain: i64,
    ) -> Result<(), RuleError> {
        if gain <= 0 {
            return Ok(());
        }
        let cap = Some(dtnext_rules_core::character::load_max_favor(package));
        for inst in dtnext_rules_core::squad::squad_inst_ids(squad) {
            let inst = inst.to_string();
            let points = battle_favor(state, self.group, &inst, gain);
            dtnext_rules_core::favor::add_points(state, Some(package), &inst, points, cap)?;
        }
        Ok(())
    }

    pub(crate) fn after_grant(
        &self,
        state: &mut PlayerState,
        package: &Package,
        battle: &GrantedBattle<'_>,
    ) -> Result<(), RuleError> {
        if battle.rank < 2 {
            return Ok(());
        }
        let Some(group) = Group::load(package, self.group)? else {
            return Ok(());
        };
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

pub(crate) fn save_replay(
    state: &mut PlayerState,
    stage: &str,
    battle_id: &str,
) -> Result<(), RuleError> {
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
) -> Result<Option<String>, RuleError> {
    let Some(group) = current_group(state, package, now)? else {
        return Ok(None);
    };
    if is_retro && group.id != RETRO || !group.is_stage_open(package, stage, now) {
        return Ok(None);
    }
    let Some(node) = group.stage_node(stage) else {
        return Ok(None);
    };
    let Some(place) = group.nodes[node].str("PlaceId") else {
        return Ok(None);
    };
    let zone = place_zone(&group, place)?;
    let ready = zone_ready(state, &group, package, now, zone)
        && (stage_state(state, stage) >= 2
            || (step(state, "places", place) == DONE
                && node_unlockable(state, &group, node, group.nodes[node])));
    Ok(ready.then(|| group.id.to_owned()))
}

fn equipped(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
) -> Result<Vec<String>, RuleError> {
    let Some(group) = Group::load(package, group_id)? else {
        return Ok(Vec::new());
    };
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

fn first_compass(stage: &str, ap: i64) -> i64 {
    match stage.strip_prefix("act17side_") {
        Some("01" | "02" | "03") => 30,
        Some("04" | "05") => 40,
        Some("06" | "07") => 60,
        Some("08" | "09" | "10") => 80,
        Some("ex01" | "ex02") => 40,
        Some("ex03" | "ex04" | "ex05" | "ex06") => 60,
        Some("ex07" | "ex08") => 80,
        Some("s01_a" | "s01_b") => 40,
        Some("s02_a" | "s02_b") => 60,
        Some("s03_a" | "s03_b" | "s04_a" | "s04_b") => 80,
        Some("s05") => 100,
        _ => ap,
    }
}

fn battle_favor(state: &mut PlayerState, group: &str, inst: &str, base: i64) -> f64 {
    let boosted = matches!(group, ORIGINAL | REISSUE)
        && state
            .get_str(&["troop", "chars", inst, "charId"])
            .is_some_and(|id| FAVOR_BONUS_CHARS.contains(&id.as_str()));
    base as f64 * if boosted { 1.5 } else { 1.0 }
}
