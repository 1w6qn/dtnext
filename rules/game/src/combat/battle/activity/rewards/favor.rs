use dtnext_rules_core::prelude::*;
use super::super::drops::Rewards;
use super::super::SharedStage;
use super::super::{obsidian, volcano, Battle, StandardBattleFinishOutcome};
use crate::act20side::{self, battle as cart};
use crate::multiplayer::interlock;
use crate::act46side::battle as snow_mountain;
use crate::activities::shared::side_story::SideStory;
use crate::activity_checkin::year5;
use dtnext_rules_core::squad::squad_inst_ids;

type FavorBonus = fn(&Package, &str, i64, &str) -> bool;

const STAGE_BONUSES: &[(fn(&str) -> bool, FavorBonus)] = &[
    (act20side::stage_belongs, cart::favor_bonus),
    (crate::act29side::stage_belongs, crate::act29side::favor_bonus),
    (crate::act21side::stage_belongs, crate::act21side::economy::favor_bonus),
    (interlock::stage_belongs, interlock::favor_bonus),
    (crate::act35side::stage_belongs, crate::act35side::favor_bonus),
    (crate::act36side::is_stage, crate::act36side::favor_bonus),
    (crate::act38side::stage_belongs, crate::act38side::favor_bonus),
    (crate::act44side::stage_belongs, crate::act44side::favor_bonus),
    (snow_mountain::stage_belongs, snow_mountain::favor_bonus),
];

impl Battle<'_> {
    pub(in super::super::super) fn apply_favor(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        rewards: &Rewards<'_>,
    ) -> RuleResult {
        let activities = &self.activities;
        let (package, started_at) = (activities.package, activities.started_at);
        let stage = self.stage;
        let collection_boost = if !outcome.campaign && crate::story_collection::entered(state) {
            crate::story_collection::battle_favor(Some(package), started_at, &stage.stage_id)?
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
        } else {
            year5_favor
        };
        let stage_activity_boost = if let Some(entry) = activities.obsidian_entry {
            obsidian::battle_favor(package, entry.edition, started_at)?
        } else {
            match activities.shared {
                SharedStage::DefaultActivity => crate::default_activity::battle_favor(package, &stage.stage_id, started_at),
                SharedStage::Retro => Vec::new(),
                SharedStage::Act9d0 | SharedStage::Other => {
                    crate::act9d0::battle_favor(package, &stage.stage_id, started_at)?
                }
            }
        };
        let boosts = [boosted_chars, &collection_boost, &stage_activity_boost];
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
        let Some(cap) = dtnext_rules_core::character::load_max_favor(package) else { return Ok(()) };
        let story = SideStory::for_stage(stage);
        let stage_bonus = STAGE_BONUSES.iter()
            .find(|(belongs, _)| belongs(stage))
            .map(|(_, bonus)| *bonus)
            .or_else(|| story.map(|story| story.favor_bonus));
        let event_bonus: Option<fn(&Package, i64, &str) -> bool> = if crate::act45side::stage_belongs(stage) {
            Some(crate::act45side::favor_bonus)
        } else {
            crate::act25side::content::stage_belongs(stage).then_some(crate::act25side::content::favor_bonus)
        };
        let needs_char = stage_bonus.is_some() || event_bonus.is_some()
            || activities.gunsmith.is_some()
            || boosts.iter().any(|group| !group.is_empty())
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
                if event_bonus.is_some_and(|check| check(package, started_at, &char_id))
                    || activities.gunsmith.as_ref().is_some_and(|gunsmith| gunsmith.favor_bonus(&char_id))
                    || stage_bonus.is_some_and(|check| check(package, stage, started_at, &char_id))
                    || boosts.iter().any(|group| group.contains(&char_id.as_str()))
                    || mainss_favored.contains(&char_id.as_str())
                {
                    points *= 1.5;
                }
                if mainline_bp.is_some() || main_buff.is_some() {
                    let percent = mainline_bp.map_or(0, |bonus| bonus.favor_percent(&char_id))
                        + main_buff.map_or(0, |bonus| bonus.percent(&char_id));
                    points *= 1.0 + percent as f64 / 100.0;
                }
            }
            crate::progression::favor::add_points(state, Some(package), &inst, points, Some(cap))?;
        }
        Ok(())
    }

    pub(in super::super::super) fn record_ap(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        ap_spent: i64,
    ) -> RuleResult {
        if outcome.complete_times_delta > 0 && !outcome.campaign {
            outcome.year5_settled |= year5::record_ap(
                state,
                self.activities.package,
                self.activities.started_at,
                &self.stage.stage_id,
                ap_spent,
            )?;
        }
        Ok(())
    }
}
