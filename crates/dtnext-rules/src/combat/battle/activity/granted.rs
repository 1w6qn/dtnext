use dtnext_rules_core::report::battle_stats_payload;
use dtnext_state::PlayerState;

use super::SharedStage;
use super::{Battle, RuleError, StandardBattleFinishOutcome};
use crate::activities::missions::StageMissionActivity;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::activities::shared::battle::GrantedBattle;
use crate::activity_checkin::year5;
use dtnext_rules_core::squad::squad_inst_ids;

impl Battle<'_> {
    pub(in super::super) fn after_grant(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        mission_ctx: &crate::mission::BattleMissionCtx,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let (report, victory_state) = (self.report, self.rank);
        let (complete_state, kills, assist_friend) =
            (outcome.complete_state, outcome.kills, outcome.assist_friend);
        let (enemy_stats, extra_info, total_heal) = battle_stats_payload(report);
        if activities.shared == SharedStage::DefaultActivity {
            crate::activities::missions::record_default_activity_battle(state, package, mission_ctx)?;
        }
        if activities.shared == SharedStage::Act9d0 {
            crate::activities::missions::record_act9d0_battle(
                state,
                package,
                started_at,
                mission_ctx,
                &extra_info,
                &enemy_stats,
            )?;
        }
        let granted_battle = GrantedBattle {
            stage: &stage.stage_id,
            rank: victory_state,
            now,
            squad: &outcome.squad,
            stats: &report["battleData"]["stats"],
            first_rewards: &outcome.first_rewards,
            drop_rewards: &outcome.drop_rewards,
        };
        if let Some(gunsmith) = &activities.gunsmith {
            gunsmith.after_grant(state, package, &granted_battle, &mut outcome.activity_push)?;
        }
        if crate::act25side::content::stage_belongs(&stage.stage_id) {
            crate::act25side::settle_battle(
                state,
                package,
                now,
                &stage.stage_id,
                complete_state,
                &report["battleData"]["stats"],
            )?;
        }
        if let Some(id) = activities.act27_id {
            crate::activities::missions::record_act27side_battle(
                state,
                package,
                id,
                &crate::activities::missions::Act27sideBattle {
                    stage: &stage.stage_id,
                    rank: victory_state,
                    enemy_stats: &enemy_stats,
                    extra_info: &extra_info,
                },
            )?;
        }
        if let Some(id) = activities.act24_id {
            outcome.act24side = crate::act24side::finish_battle(
                state,
                package,
                &crate::act24side::MissionBattle {
                    id,
                    started: started_at,
                    now,
                    stage: &stage.stage_id,
                    battle_id: self.battle_id,
                    rank: complete_state,
                    first_clear: outcome.first_clear,
                    enemy_stats: &enemy_stats,
                    extra_info: &extra_info,
                },
            )?;
        }
        if crate::act21side::stage_belongs(&stage.stage_id) {
            crate::activities::missions::record_siracusano_battle(
                state,
                package,
                started_at,
                &crate::activities::missions::SiracusanoBattle {
                    stage: &stage.stage_id,
                    rank: victory_state,
                    enemy_stats: &enemy_stats,
                    extra_info: &extra_info,
                    char_stats: &report["battleData"]["stats"]["charStats"],
                    squad: &outcome.squad,
                },
            )?;
            settle_activity_medals(state, package, started_at, ActivityScope::Siracusano)?;
        }
        crate::activities::missions::record_lone_trail_battle(state, package, started_at, &stage.stage_id, victory_state)?;
        if crate::act29side::stage_belongs(&stage.stage_id) {
            crate::activities::missions::record_act29side_battle(
                state,
                package,
                started_at,
                &stage.stage_id,
                victory_state,
                &extra_info,
            )?;
        }
        crate::activities::missions::record_informant_battle(state, package, started_at, &stage.stage_id, victory_state)?;
        StageMissionActivity::Firework.record_battle(state, package, started_at, &stage.stage_id, victory_state)?;
        if crate::act11d0::stage_belongs(&stage.stage_id) {
            crate::activities::missions::record_wolumonde_battle(
                state,
                package,
                started_at,
                &crate::activities::missions::WolumondeBattle {
                    stage: &stage.stage_id,
                    rank: complete_state,
                    kills,
                    squad_size: squad_inst_ids(&outcome.squad).len() + usize::from(assist_friend),
                    enemy_stats: &enemy_stats,
                    extra_info: &extra_info,
                },
            )?;
        }
        if let Some(deep_sea) = &activities.deep_sea {
            deep_sea.after_grant(
                state,
                package,
                &GrantedBattle {
                    rank: complete_state,
                    ..granted_battle
                },
            )?;
        }
        let medal_outcome = crate::medal_progress::record_battle_stats(
            state,
            package,
            now,
            started_at,
            &crate::medal_progress::BattleMedalStats {
                stage_id: &stage.stage_id,
                complete_state,
                enemy_stats: &enemy_stats,
                char_stats: &report["battleData"]["stats"]["charStats"],
                extra_info: &extra_info,
                total_heal,
                deepsea_tech: activities
                    .deep_sea
                    .as_ref()
                    .and_then(|setup| setup.tech.as_deref()),
            },
        )?;
        outcome.medals = medal_outcome.achieved;
        if complete_state >= 2 {
            if stage.zone_id == year5::ZONE_ID {
                outcome.fifth_anniv_settled = crate::fifth_anniv::on_battle_clear(
                    state,
                    package,
                    now,
                    &stage.stage_id,
                    complete_state,
                    &outcome.squad,
                )?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn finish(
        &self,
        state: &mut PlayerState,
        stage_id: &str,
        outcome: &StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        if let Some(settlement) = &activities.interlock {
            settlement.on_clear(
                state,
                activities.package,
                activities.now,
                activities.pending,
                stage_id,
                outcome.complete_state == 3 && !outcome.is_replay && !outcome.auto_replay_cancelled,
            )?;
        }
        Ok(())
    }
}
