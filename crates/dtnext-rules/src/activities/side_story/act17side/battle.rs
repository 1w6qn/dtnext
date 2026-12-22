use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use super::*;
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
