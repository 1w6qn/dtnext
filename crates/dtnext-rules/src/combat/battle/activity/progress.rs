use dtnext_rules_core::report::battle_stats_payload;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::Value;

use super::super::FAIL_STATE;
use super::SharedStage;
use super::{
    crystal_arrow, obsidian, volcano, Battle, BattleStage, ObsidianEdition, RuleError,
    StandardBattleFinishOutcome,
};
use crate::activities::missions::StageMissionActivity;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::act20side;
use crate::act32side;
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;

impl Battle<'_> {
    pub(in super::super) fn record_encounters(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let (report, pending) = (self.report, activities.pending);
        let (complete_state, kills) = (outcome.complete_state, outcome.kills);
        if activities.kind == BattleStage::Act36Side {
            outcome.act36side_unlock = crate::act36side::record_discoveries(
                state,
                package,
                &stage.stage_id,
                started_at,
                &report["battleData"]["stats"],
            )?;
        }
        if activities.act24_id == Some(crate::act24side::COLLAB_SEQUEL) {
            crate::act24side::record_encounters(state, package, &report["battleData"]["stats"])?;
        }
        if act20side::stage_belongs(&stage.stage_id) && act20side::active_id(package, started_at).is_some() {
            let (_, extra_info, _) = battle_stats_payload(report);
            let accessories =
                Vec::<String>::deserialize(&pending["cartParts"]).unwrap_or_default();
            crate::activities::missions::record_act20side_battle(
                state,
                package,
                started_at,
                &crate::activities::missions::Act20sideBattle {
                    stage_id: &stage.stage_id,
                    stars: complete_state,
                    kills,
                    clears: i64::from(complete_state >= 2),
                    extra_info: &extra_info,
                    accessories: &accessories,
                },
            )?;
        }
        if let Some(id) = activities.act27_id {
            volcano::record_campaign(state, package, id, &stage.stage_id, kills)?;
        }
        if activities.kind == BattleStage::Act32Side {
            crystal_arrow::record_campaign(state, package, &stage.stage_id, started_at, kills)?;
        }
        if activities.shared == SharedStage::Act9d0 {
            crate::act9d0::record_campaign(state, package, started_at, now, &stage.stage_id, kills)?;
        }
        if activities.kind == BattleStage::ArkOdc {
            crate::arkodc::record_campaign(state, package, &stage.stage_id, started_at, kills)?;
        }
        crate::mission::on_act3d0_enemy_kills(state, package, now, kills)?;
        if let Some(entry) = activities
            .obsidian_entry
            .filter(|entry| entry.edition == ObsidianEdition::Original)
        {
            let refund = if complete_state == FAIL_STATE {
                entry.ticket_fail_return
            } else {
                0
            };
            crate::mission::on_act3d0_battle(
                state,
                package,
                now,
                &stage.stage_id,
                i64::from(complete_state >= 2),
                entry.ticket_cost - refund,
            )?;
        }
        Ok(())
    }

    pub(in super::super) fn failure_refund(&self, full_refund: bool, charged: i64, deferred: bool) -> i64 {
        let trial = self.activities.interlock.is_some();
        let base = self.stage.ap_fail_return;
        if full_refund && !trial {
            charged
        } else if deferred || self.stage.zone_id == year5::ZONE_ID || self.activities.mainss() || trial {
            self.activities
                .pending
                .get("apFailReturn")
                .and_then(Value::as_i64)
                .unwrap_or(base)
        } else {
            base
        }
    }

    fn record_dossoles(
        &self,
        state: &mut PlayerState,
        outcome: &StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        let Some(activity_id) = self.dossoles_id else {
            return Ok(());
        };
        let pending = self.activities.pending;
        let charms: Vec<_> = pending
            .get("act12Charms")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        crate::act12side::on_battle(
            state,
            self.activities.package,
            self.activities.now,
            &crate::act12side::MissionBattle {
                activity_id,
                stage_id: &self.stage.stage_id,
                complete_state: outcome.complete_state,
                kills: outcome.kills,
                charms: &charms,
                stats: self.report.get("battleData").and_then(|data| data.get("stats")),
            },
        )?;
        Ok(())
    }

    pub(in super::super) fn on_failure(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        if let Some(entry) = self.activities.obsidian_entry {
            outcome.item_return = obsidian::refund_tickets(state, &entry, entry.ticket_fail_return)?;
        }
        self.record_dossoles(state, outcome)?;
        self.settle_dossoles_medals(state)
    }

    pub(super) fn settle_dossoles_medals(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        if self.dossoles_id.is_some() {
            settle_activity_medals(state, self.activities.package, self.activities.now, ActivityScope::Dossoles)?;
        }
        Ok(())
    }

    pub(in super::super) fn record_progress(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        state_before: i64,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let (report, victory_state) = (self.report, self.rank);
        let (complete_state, kills) = (outcome.complete_state, outcome.kills);
        if complete_state >= 2 || outcome.campaign {
            outcome.carving_unlock =
                crate::act35side::refresh(state, package, now, Some((&stage.stage_id, kills)))?;
        }
        if complete_state >= 2 {
            crate::quest::record_zone_mission(
                state,
                package,
                &stage.stage_id,
                victory_state,
                &report["battleData"]["stats"],
            )?;
            crate::act13d5::on_stage_clear(state, package, now, &stage.stage_id)?;
            crate::act9d0::on_clear(state, package, now, &stage.stage_id)?;
            if activities.kind == BattleStage::Act5d0 {
                crate::activities::missions::record_act5d0_battle(
                    state,
                    package,
                    started_at,
                    &stage.stage_id,
                    victory_state,
                    &report["battleData"]["stats"],
                )?;
            } else if stage.stage_id == crate::act5d0::MAIN_ENTRY && state_before < 2 {
                crate::act5d0::refresh(state, package, now)?;
            }
            if stage.stage_id == crate::act19side::MAIN_ENTRY && state_before < 2 {
                crate::act19side::refresh(state, package, now)?;
            }
            if activities.kind == BattleStage::Act19Side {
                crate::activities::missions::record_act19side_battle(
                    state,
                    package,
                    started_at,
                    &stage.stage_id,
                    complete_state,
                )?;
                crate::act19side::hidden::record_battle(
                    state,
                    package,
                    &stage.stage_id,
                    complete_state,
                    &report["battleData"]["stats"],
                )?;
            }
            outcome.informant_unlock = crate::act44side::refresh(state, package, now, Some(&stage.stage_id))?;
            outcome.newspaper_unlocks =
                crate::act55side::refresh(state, package, now, Some(&stage.stage_id))?;
            outcome.tuning_unlock =
                crate::act29side::on_battle_clear(state, package, now, &stage.stage_id, state_before)?;
            if activities.kind == BattleStage::Act32Side {
                outcome.trap_unlocks =
                    crystal_arrow::record_clear(state, package, &stage.stage_id, started_at, complete_state)?;
            }
            if snow_mountain::stage_belongs(&stage.stage_id) {
                outcome.snow_trap_unlocks =
                    snow_mountain::record_trap_clear(state, package, started_at, &stage.stage_id)?;
                StageMissionActivity::Rebuild.record_battle(
                    state,
                    package,
                    started_at,
                    &stage.stage_id,
                    complete_state,
                )?;
            }
        }
        if activities.kind == BattleStage::Act36Side {
            crate::activities::missions::record_act36side_clear(
                state,
                package,
                started_at,
                &stage.stage_id,
                complete_state,
            )?;
        }
        self.record_dossoles(state, outcome)?;
        if stage.stage_id == "act20side_tr01" && complete_state >= 2 {
            act20side::refresh_workshop(state, package, now)?;
        }
        if state_before < 2 && complete_state >= 2 && !outcome.campaign {
            act20side::notify_workshop_unlock(state, package, &stage.stage_id, now)?;
        }
        if outcome.complete_times_delta > 0 && !outcome.campaign {
            crate::activities::missions::advance_act55side_missions(state, package, started_at, &stage.stage_id)?;
            outcome.tarot = crate::act54side::battle_clear(
                state,
                package,
                now,
                started_at,
                stage,
                self.battle_id,
                state_before >= 2,
            )?;
            if crate::act54side::stage_belongs(&stage.stage_id) {
                crate::activities::missions::refresh_act54side_missions(state, package, started_at)?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn before_unlock(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        if activities.shared != SharedStage::Retro {
            crate::act9d0::record_participation(state, package, &stage.stage_id, started_at)?;
        }
        outcome.mainss |= crate::mainss::on_clear(state, package, &stage.stage_id, started_at, now)?;
        if activities.mainss_activity == Some("act4mainss") {
            crate::mainline_clue::record_battle(state, package, &stage.stage_id, self.report)?;
        }
        Ok(())
    }

    pub(in super::super) fn after_unlock(
        &mut self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        state_before: i64,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let victory_state = self.rank;
        if stage.stage_id == crate::default_activity::MAIN_ENTRY
            && crate::default_activity::rewarding(package, now)
        {
            crate::default_activity::refresh(state, package, now)?;
            crate::activities::missions::refresh_default_activity_missions(state, package, now)?;
        }
        if activities.kind == BattleStage::ArkOdc
            || (stage.stage_id == crate::arkodc::MAIN_STAGE && state_before < 2)
        {
            outcome.arkodc_push =
                crate::arkodc::on_stage_clear(state, package, now, &stage.stage_id, state_before < 2)?;
        }
        outcome.firework_unlocks = crate::act38side::refresh(state, package, now, Some(&stage.stage_id))?;
        crate::act21side::on_public_stage_clear(state, package, &stage.stage_id, started_at)?;
        outcome.activity_push.extend(crate::act25side::on_stage_clear(
            state,
            package,
            now,
            &stage.stage_id,
        )?);
        if stage.stage_id == act32side::MAIN_ENTRY {
            act32side::refresh(state, package, now)?;
        }
        if stage.stage_id == crate::act36side::MAIN_ENTRY
            && state_before < 2
            && crate::act36side::rewarding(package, now)
        {
            crate::act36side::refresh(state, package, now)?;
            outcome.act36side_entered = true;
        }
        if crate::act45side::stage_belongs(&stage.stage_id) {
            crate::activities::missions::record_act45side_battle(
                state,
                package,
                started_at,
                &stage.stage_id,
                victory_state,
            )?;
        } else if stage.stage_id == crate::act45side::MAIN_ENTRY {
            crate::activities::missions::refresh_act45side_missions(state, package, now)?;
        }
        if crate::act45side::stage_belongs(&stage.stage_id) || stage.stage_id == crate::act45side::MAIN_ENTRY
        {
            outcome.act45side_push = crate::act45side::refresh(state, package, now)?;
        }
        self.act13side_victory = outcome.complete_times_delta > 0
            && stage.stage_id.starts_with("act13side_")
            && crate::act13side::playing(package, now)
            && activities
                .pending
                .get("entry")
                .and_then(Value::as_str)
                .is_none_or(|entry| entry == "quest");
        if self.act13side_victory {
            crate::act13side::battle::record_win(
                state,
                package,
                now,
                &stage.stage_id,
                victory_state,
                &self.report["battleData"]["stats"],
                &outcome.squad,
            )?;
        }
        Ok(())
    }
}
