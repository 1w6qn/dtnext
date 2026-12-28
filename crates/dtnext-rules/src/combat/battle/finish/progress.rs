use dtnext_rules_core::prelude::*;
use dtnext_state::DungeonStageField;

use super::super::stage_progress;
use super::{activity, six_star_selected_tags, Settlement, COMPLETE_STATE};
use crate::mission::{self, BattleMissionCtx, CollectionBattle};

impl Settlement<'_, super::cost::Cost> {
    pub(super) fn record_progress(
        &mut self,
        state: &mut PlayerState,
        activity: &mut activity::Battle<'_>,
    ) -> RuleResult<bool> {
        let runs = self.phase.runs;
        let (package, stage, now) = (self.package, self.stage, self.now);
        let passed = self.passed();
        let outcome = &mut self.outcome;
        let (complete_state, campaign_entry, is_replay) =
            (outcome.complete_state, outcome.campaign, outcome.is_replay);
        let state_before = {
            let mut entry = state.dungeon_stage_entry_with_defaults(&stage.stage_id)?;
            let state_before = entry.get(DungeonStageField::State);
            let first_clear = state_before != COMPLETE_STATE && complete_state == COMPLETE_STATE;
            outcome.first_clear = first_clear;
            if first_clear {
                outcome.evidence.hit("首次达成完整通关评级");
            }
            let state_after = if state_before != COMPLETE_STATE {
                complete_state
            } else {
                state_before
            };
            outcome.state_after = state_after;
            entry.set(DungeonStageField::State, state_after);
            if passed {
                let times = entry
                    .get(DungeonStageField::CompleteTimes)
                    .saturating_add(runs);
                entry.set(DungeonStageField::CompleteTimes, times);
                outcome.complete_times_delta = runs;
            }
            state.put_dungeon_stage_entry(entry)?;
            state_before
        };
        let first_pass = !rank_passed(state_before) && passed && !campaign_entry && !is_replay;
        if first_pass {
            outcome.evidence.hit("首次非代理通过关卡");
            crate::open_server::v3::on_resource_stage_clear(state, package, &stage.stage_id, now)?;
        }
        activity.record_progress(state, outcome, state_before)?;
        if !campaign_entry {
            let selected = six_star_selected_tags(state, self.pending, &stage.stage_id);
            outcome.six_star_gain = crate::six_star::accrue_six_star_point(
                state,
                package,
                &stage.stage_id,
                complete_state,
                outcome.is_practice,
                &selected,
            )?;
        }
        if passed {
            activity.before_unlock(state, outcome)?;
            outcome.unlock_stages = stage_progress::on_stage_clear(
                state,
                package,
                &stage.stage_id,
                complete_state,
                now,
            )?;
            activity.after_unlock(state, outcome, state_before)?;
        }
        outcome.changed = true;
        Ok(first_pass)
    }

    pub(super) fn mission_context(&self) -> BattleMissionCtx {
        let outcome = &self.outcome;
        BattleMissionCtx {
            stage_id: self.stage.stage_id.clone(),
            complete_state: outcome.complete_state,
            kills: outcome.kills,
            is_practice: outcome.is_practice,
            is_replay: outcome.is_replay,
            assist_friend: outcome.assist_friend,
            auto_replay_cancelled: outcome.auto_replay_cancelled,
            campaign: outcome.campaign,
            complete_times: outcome.complete_times_delta,
        }
    }

    pub(super) fn record_ap_spent(&mut self, state: &mut PlayerState, ap_spent: i64) -> RuleResult {
        self.outcome.evidence.ap_spent = Some(ap_spent);
        let (package, now) = (self.package, self.now);
        crate::mission_progress::on_cost_ap(state, package, ap_spent)?;
        crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap_spent)?;
        mission::on_collection_battle(
            state,
            package,
            now,
            &CollectionBattle {
                stage_id: &self.stage.stage_id,
                started_at: self.started_at,
                ap_spent,
                rank: self.outcome.complete_state,
                kills: self.outcome.kills,
                campaign: self.outcome.campaign,
                squad: &self.outcome.squad,
            },
        )
    }

    pub(super) fn record_missions(
        &self,
        state: &mut PlayerState,
        mission_ctx: &BattleMissionCtx,
        ap_spent: i64,
        first_pass: bool,
    ) -> RuleResult {
        let (stage, package, now) = (self.stage, self.package, self.now);
        mission::mission_only::record_battle(state, package, now, ap_spent, self.outcome.kills)?;
        mission::on_newcomer_unlock(state, package, &stage.stage_id, now)?;
        let enemy_stats = self
            .stats
            .and_then(|stats| stats.get("enemyStats"))
            .filter(|rows| rows.is_array())
            .or_else(|| self.battle_data?.pointer("/stats/enemyStats"))
            .unwrap_or(&Value::Null);
        mission::on_battle_finish_with_enemy_stats(state, package, now, mission_ctx, enemy_stats)?;
        // 本场消耗和战报结算后再开放特勤周任务，从下一场开始累计。
        if first_pass {
            crate::mission_progress::on_special_board_stage_clear(
                state,
                package,
                &stage.stage_id,
                now,
            )?;
        }
        Ok(())
    }

    pub(super) fn record_equipment_progress(&mut self, state: &mut PlayerState) -> RuleResult {
        if let Some(stats) = self.stats {
            self.outcome.equip_missions = crate::equipment_mission::record_battle_progress(
                state,
                self.package,
                &crate::equipment_mission::EquipBattleInput {
                    stage_id: &self.stage.stage_id,
                    complete_state: self.outcome.complete_state,
                    squad: &self.outcome.squad,
                    assist_char: self.pending.field_str("assistFriend"),
                    stats,
                },
            )?;
        }
        Ok(())
    }
}
