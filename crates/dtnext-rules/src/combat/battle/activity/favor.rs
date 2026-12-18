use dtnext_state::PlayerState;

use super::drops::Rewards;
use super::SharedStage;
use super::{crystal_arrow, obsidian, volcano, Battle, RuleError, StandardBattleFinishOutcome};
use crate::act20side::{self, battle as cart};
use crate::act32side;
use crate::act46side::battle as snow_mountain;
use crate::activities::shared::sidestory::SideStory;
use crate::activity_checkin::year5;
use dtnext_rules_core::squad::squad_inst_ids;

impl Battle<'_> {
    pub(in super::super) fn apply_favor(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        rewards: &Rewards<'_>,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at) = (activities.package, activities.started_at);
        let stage = self.stage;
        let casimir_boost = crate::act13d5::battle_favor(Some(package), started_at, &stage.stage_id);
        let collection_boost = if !outcome.campaign && crate::story_collection::entered(state) {
            crate::story_collection::battle_favor(Some(package), started_at, &stage.stage_id)
        } else {
            Vec::new()
        };
        outcome.story_collection |= !collection_boost.is_empty();
        let year5_favor = if outcome.campaign {
            &[][..]
        } else {
            year5::favor_bonus(package, &stage.stage_id, started_at)
        };
        if outcome.complete_times_delta > 0 && !outcome.campaign {
            outcome.year5_settled = rewards.year5_drops.is_some() || !year5_favor.is_empty();
        }
        let boosted_chars = if let Some(id) = activities.act24_id {
            crate::act24side::favor(id)
        } else if activities.act27_id.is_some() {
            volcano::FAVOR.as_slice()
        } else if self.dossoles_id.is_some() {
            crate::act12side::FAVOR.as_slice()
        } else if self.act13side_victory {
            crate::act13side::FAVOR_CHARS
        } else if !year5_favor.is_empty() {
            year5_favor
        } else {
            casimir_boost.as_slice()
        };
        let stage_activity_boost = if activities.shared == SharedStage::DefaultActivity {
            crate::default_activity::battle_favor(package, &stage.stage_id, started_at)
        } else if activities.shared == SharedStage::Act9d0 {
            crate::act9d0::battle_favor(package, &stage.stage_id, started_at)
        } else {
            Vec::new()
        };
        let combined_boost;
        let boosted_chars = if collection_boost.is_empty() && stage_activity_boost.is_empty() {
            boosted_chars
        } else {
            combined_boost = boosted_chars
                .iter()
                .copied()
                .chain(collection_boost)
                .chain(stage_activity_boost)
                .collect::<Vec<_>>();
            combined_boost.as_slice()
        };
        if let Some(deep_sea) = &activities.deep_sea {
            return deep_sea.apply_favor(state, package, &outcome.squad, outcome.favor_gain);
        }
        let mainss_favored = crate::mainss::favored(package, stage, started_at);
        outcome.mainss |= !mainss_favored.is_empty();
        let gain = outcome.favor_gain;
        if gain <= 0 {
            return Ok(());
        }
        let mainline_bp = rewards.mainline_bp.active.then_some(&rewards.mainline_bp);
        let main_buff = rewards.main_buff.as_ref();
        let stage = stage.stage_id.as_str();
        let cap = Some(dtnext_rules_core::character::load_max_favor(package));
        let story = SideStory::for_stage(stage);
        let has_event_bonus = crate::act11d0::stage_belongs(stage)
            || crate::act19side::stage_belongs(stage)
            || act20side::stage_belongs(stage)
            || crate::act21side::stage_belongs(stage)
            || crate::multiplayer::interlock::stage_belongs(stage)
            || crate::act25side::content::stage_belongs(stage)
            || crate::act29side::stage_belongs(stage)
            || act32side::stage_belongs(stage)
            || crate::act36side::is_stage(stage)
            || crate::act38side::stage_belongs(stage)
            || activities.gunsmith.is_some()
            || crate::act44side::stage_belongs(stage)
            || crate::act45side::stage_belongs(stage)
            || snow_mountain::stage_belongs(stage)
            || story.is_some();
        let needs_char = has_event_bonus
            || activities.obsidian_entry.is_some()
            || !boosted_chars.is_empty()
            || !mainss_favored.is_empty()
            || mainline_bp.is_some()
            || main_buff.is_some();
        for inst in squad_inst_ids(&outcome.squad) {
            let mut points = gain as f64;
            let inst = inst.to_string();
            if let Some(char_id) = needs_char
                .then(|| state.get_str(&["troop", "chars", &inst, "charId"]))
                .flatten()
            {
                if activities
                    .obsidian_entry
                    .is_some_and(|entry| obsidian::favor_boost(package, entry.edition, started_at, &char_id))
                {
                    points *= 1.5;
                }
                if has_event_bonus {
                    if crate::act11d0::stage_belongs(stage) {
                        points = crate::act11d0::favor_gain(package, stage, started_at, &char_id, gain);
                    } else if crate::act21side::stage_belongs(stage) {
                        points =
                            crate::act21side::economy::favor_gain(package, stage, started_at, &char_id, gain);
                    } else if crate::act25side::content::stage_belongs(stage)
                        || crate::act45side::stage_belongs(stage)
                    {
                        let bonus = if crate::act45side::stage_belongs(stage) {
                            crate::act45side::favor_bonus(package, started_at, &char_id)
                        } else {
                            crate::act25side::content::favor_bonus(package, started_at, &char_id)
                        };
                        if bonus {
                            points *= 1.5;
                        }
                    } else if let Some(gunsmith) = &activities.gunsmith {
                        if gunsmith.favor_bonus(&char_id) {
                            points *= 1.5;
                        }
                    } else if cart::favor_bonus(package, stage, started_at, &char_id)
                        || crate::act29side::favor_bonus(package, stage, started_at, &char_id)
                        || crate::act19side::favor_bonus(package, stage, started_at, &char_id)
                        || crate::multiplayer::interlock::favor_bonus(package, stage, started_at, &char_id)
                        || crystal_arrow::favor_bonus(package, stage, started_at, &char_id)
                        || crate::act36side::favor_bonus(package, stage, started_at, &char_id)
                        || crate::act38side::favor_bonus(package, stage, started_at, &char_id)
                        || crate::act44side::favor_bonus(package, stage, started_at, &char_id)
                        || snow_mountain::favor_bonus(package, stage, started_at, &char_id)
                        || story
                            .is_some_and(|story| (story.favor_bonus)(package, stage, started_at, &char_id))
                    {
                        points *= 1.5;
                    }
                }
                if boosted_chars.contains(&char_id.as_str()) {
                    points *= 1.5;
                }
                if mainss_favored.contains(&char_id.as_str()) {
                    points *= 1.5;
                }
                if mainline_bp.is_some() || main_buff.is_some() {
                    let percent = mainline_bp.map_or(0, |bonus| bonus.favor_percent(&char_id))
                        + main_buff.map_or(0, |bonus| bonus.percent(&char_id));
                    points *= 1.0 + percent as f64 / 100.0;
                }
            }
            crate::progression::favor::add_points(state, Some(package), &inst, points, cap)?;
        }
        Ok(())
    }

    pub(in super::super) fn record_ap(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        total_won_ap: i64,
    ) -> Result<(), RuleError> {
        if outcome.complete_times_delta > 0 && !outcome.campaign {
            outcome.year5_settled |= year5::record_ap(
                state,
                self.activities.package,
                self.activities.started_at,
                &self.stage.stage_id,
                total_won_ap.saturating_sub(outcome.ap_fail_return),
                self.activities
                    .pending
                    .get("isRetro")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true),
            )?;
        }
        Ok(())
    }
}
