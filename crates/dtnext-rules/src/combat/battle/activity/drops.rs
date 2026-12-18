use dtnext_data::Record;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;

use super::super::{drop_patterns, roll_stage_drops};
use super::SharedStage;
use super::{crystal_arrow, obsidian, volcano, Battle, BattleStage, RuleError, StandardBattleFinishOutcome};
use crate::act20side::battle as cart;
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;
use crate::grant::grant_rewards;
use dtnext_rules_core::item::grant_ap;
use dtnext_rules_core::random::seeded_stage_drop;
use dtnext_rules_core::stage::COMPLETE_STATE;

/// 首通候选和主线信赖加成均依赖关卡进度写入前的状态。
pub(in super::super) struct Rewards<'a> {
    first: Vec<RewardBundle>,
    charged: i64,
    pub(super) year5_drops: Option<Record<'a>>,
    pub(super) main_buff: Option<crate::mission::main_buff::FavorBonus>,
    pub(super) mainline_bp: crate::mainline_bp::BattleBonus,
}

#[derive(Default)]
struct Drops {
    first: Vec<RewardBundle>,
    normal: Vec<RewardBundle>,
    unusual: Vec<RewardBundle>,
    additional: Vec<RewardBundle>,
    furniture: Vec<RewardBundle>,
}

impl<'a> Battle<'a> {
    pub(in super::super) fn prepare_rewards(&self, charged: i64) -> Rewards<'a> {
        let activities = &self.activities;
        let (package, started_at) = (activities.package, activities.started_at);
        let stage = self.stage;
        let mut first_reward_bundles = stage.first_rewards.clone();
        let year5_drops = (!self.stage.is_campaign() && stage.zone_id == year5::ZONE_ID)
            .then(|| year5::stages::temporary_drops(package, &stage.stage_id, started_at))
            .flatten();
        crate::mainss::first_rewards(package, &stage.stage_id, started_at, &mut first_reward_bundles);
        if activities.kind == BattleStage::Act19Side {
            crate::act19side::hidden::adjust_first_clear_rewards(&stage.stage_id, &mut first_reward_bundles);
        }
        Rewards {
            first: first_reward_bundles,
            charged,
            year5_drops,
            main_buff: None,
            mainline_bp: Default::default(),
        }
    }

    pub(in super::super) fn before_progress(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        rewards: &mut Rewards<'_>,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        if let Some(settlement) = &activities.interlock {
            outcome.ap_fail_return = settlement.refund.min(rewards.charged);
            outcome.interlock = settlement.drops.clone();
            if outcome.ap_fail_return > 0 {
                grant_ap(state, Some(package), now, outcome.ap_fail_return)?;
            }
            let points = settlement.trial_points();
            if points > 0 {
                crate::multiplayer::interlock::grant_points(
                    state,
                    Some(package),
                    now,
                    &RewardBundle::new(crate::multiplayer::interlock::POINT, points, "ACTIVITY_ITEM"),
                )?;
            }
        }
        rewards.main_buff = if outcome.campaign {
            None
        } else {
            crate::mission::main_buff::battle_bonus(state, package, started_at, stage)
        };
        Ok(())
    }

    pub(in super::super) fn grant_rewards(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        rewards: &mut Rewards<'_>,
        total_won_ap: i64,
        runs: i64,
        drop_patterns: Option<&drop_patterns::DropPatterns>,
    ) -> Result<(), RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let victory_state = self.rank;
        rewards.mainline_bp = if !outcome.campaign {
            crate::mainline_bp::settle_battle(
                state,
                package,
                started_at,
                now,
                stage,
                total_won_ap,
                victory_state == COMPLETE_STATE,
            )?
        } else {
            crate::mainline_bp::BattleBonus::default()
        };
        outcome.mainline_bp = rewards.mainline_bp.active;
        outcome.main_buff = rewards.main_buff.is_some();
        if !outcome.campaign && victory_state >= 2 {
            outcome.main_buff |= crate::mission::main_buff::on_clear(state, package, now, stage)?;
        }
        let mut drops = Drops::default();
        for round in 0..runs {
            let extra_id;
            let battle_id = if round == 0 {
                self.battle_id
            } else {
                extra_id = format!("{}:multiple:{round}", self.battle_id);
                &extra_id
            };
            // 每轮独立调整掉落，只有真实战报的首通候选参与发奖。
            let rolled = self.roll_round(state, outcome, battle_id, rewards, drop_patterns)?;
            if round == 0 {
                drops.first = rolled.first;
            }
            drops.normal.extend(rolled.normal);
            drops.unusual.extend(rolled.unusual);
            drops.additional.extend(rolled.additional);
            drops.furniture.extend(rolled.furniture);
        }
        if outcome.first_clear && activities.shared == SharedStage::Retro {
            crate::act9d0::retro_pass::record_clear(state, package, &stage.stage_id, started_at)?;
        }
        if let Some(settlement) = &activities.interlock {
            settlement.rewards(victory_state, &mut drops.first, &mut drops.unusual);
        }
        if outcome.first_clear && !drops.first.is_empty() {
            outcome.first_rewards = grant_rewards(state, Some(package), now, &drops.first)?;
        }
        if !drops.normal.is_empty() {
            outcome.drop_rewards = grant_rewards(state, Some(package), now, &drops.normal)?;
            dtnext_rules_core::reward::merge_items(&mut outcome.rewards, outcome.drop_rewards.clone());
        }
        if !drops.unusual.is_empty() {
            outcome.unusual_rewards = grant_rewards(state, Some(package), now, &drops.unusual)?;
        }
        if rewards.mainline_bp.points > 0 {
            outcome
                .unusual_rewards
                .push(crate::mainline_bp::fragment_item(rewards.mainline_bp.points));
        }
        if !drops.additional.is_empty() {
            outcome.additional_rewards = grant_rewards(state, Some(package), now, &drops.additional)?;
        }
        if !drops.furniture.is_empty() {
            outcome.furniture_rewards = grant_rewards(state, Some(package), now, &drops.furniture)?;
        }
        self.settle_dossoles_medals(state)
    }

    fn roll_round(
        &self,
        state: &mut PlayerState,
        outcome: &mut StandardBattleFinishOutcome,
        battle_id: &str,
        rewards: &mut Rewards<'_>,
        drop_patterns: Option<&drop_patterns::DropPatterns>,
    ) -> Result<Drops, RuleError> {
        let activities = &self.activities;
        let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
        let stage = self.stage;
        let victory_state = self.rank;
        let ap_charged = rewards.charged;
        let mut first_reward_bundles = std::mem::take(&mut rewards.first);
        let (mut drop_bundles, mut unusual_bundles, mut additional_bundles, mut furniture_bundles) =
            if outcome.campaign {
                Default::default()
            } else if let Some((normal, furniture)) =
                crate::act19side::drops::roll(package, started_at, &stage.stage_id, battle_id, victory_state)
            {
                (normal, Vec::new(), Vec::new(), furniture)
            } else if let Some((normal, furniture)) =
                crate::arkodc::roll_drops(package, &stage.stage_id, battle_id, victory_state)
            {
                (normal, Vec::new(), Vec::new(), furniture)
            } else {
                let observed = if victory_state == COMPLETE_STATE {
                    drop_patterns::DropPatterns::roll(
                        drop_patterns,
                        stage,
                        battle_id,
                        started_at,
                        &mut outcome.drop_coverage,
                    )
                } else {
                    None
                };
                observed.unwrap_or_else(|| {
                    let crystal_arrow_stage =
                        victory_state == COMPLETE_STATE && crate::act32side::stage_belongs(&stage.stage_id);
                    roll_stage_drops(stage, battle_id, |item_id, roll| {
                        if crystal_arrow_stage {
                            crystal_arrow::material_count(&stage.stage_id, item_id, roll)
                        } else {
                            None
                        }
                    })
                })
            };
        if let Some(drop_info) = rewards.year5_drops.filter(|_| victory_state == COMPLETE_STATE) {
            let (first, regular) = year5::stages::token_rewards(drop_info, ap_charged);
            if first > 0 {
                first_reward_bundles.push(RewardBundle::new(year5::COIN_ID, first, "ACTIVITY_ITEM"));
            }
            if regular > 0 {
                unusual_bundles.push(RewardBundle::new(year5::COIN_ID, regular, "ACTIVITY_ITEM"));
            }
        }
        if !outcome.campaign {
            if activities.kind == BattleStage::Act5d0 {
                crate::act5d0::adjust_drops(
                    package,
                    started_at,
                    &stage.stage_id,
                    battle_id,
                    victory_state,
                    &mut drop_bundles,
                );
            }
            if victory_state == COMPLETE_STATE {
                outcome.mainss |= crate::mainss::repeat_rewards(
                    state,
                    package,
                    stage,
                    started_at,
                    ap_charged,
                    &mut unusual_bundles,
                );
            }
            if crate::story_collection::entered(state) {
                outcome.story_collection |= crate::story_collection::adjust_drops(
                    package,
                    started_at,
                    stage,
                    victory_state,
                    ap_charged,
                    &mut first_reward_bundles,
                    &mut unusual_bundles,
                    &mut additional_bundles,
                );
                outcome.story_collection |= crate::story_collection::legacy::adjust_drops(
                    package,
                    started_at,
                    stage,
                    victory_state,
                    ap_charged,
                    &mut first_reward_bundles,
                    &mut unusual_bundles,
                    &mut additional_bundles,
                );
            }
            if stage.stage_id == crate::story_collection::MAIN_ENTRY
                && crate::story_collection::has_open_rewards(package, now)
            {
                crate::story_collection::refresh(state, package, now)?;
                outcome.story_collection = true;
            }
            crate::act38side::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act44side::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            snow_mountain::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act13d5::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            if activities.shared == SharedStage::DefaultActivity {
                crate::default_activity::adjust_drops(
                    package,
                    started_at,
                    stage,
                    victory_state,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            } else if activities.shared != SharedStage::Retro {
                crate::act9d0::adjust_drops(
                    package,
                    started_at,
                    stage,
                    victory_state,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            }
            crate::act29side::adjust_stage_drops(
                package,
                started_at,
                stage,
                victory_state,
                battle_id,
                &mut first_reward_bundles,
                &mut drop_bundles,
                &mut additional_bundles,
            );
            crystal_arrow::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act11d0::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            if activities.kind == BattleStage::Act19Side {
                crate::act19side::adjust_drops(
                    package,
                    started_at,
                    stage,
                    victory_state,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            }
            crate::act12side::adjust_drops(
                package,
                self.dossoles_id,
                stage,
                victory_state,
                battle_id,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act13side::battle::adjust_stage_drops(
                package,
                now,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            cart::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act21side::economy::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act25side::content::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            crate::act45side::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            volcano::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            if activities.kind == BattleStage::Act36Side {
                crate::act36side::adjust_drops(
                    stage,
                    victory_state,
                    battle_id,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            }
            if let Some(gunsmith) = &activities.gunsmith {
                gunsmith.adjust_drops(stage, victory_state, &mut first_reward_bundles, &mut drop_bundles);
            }
            crate::act54side::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                battle_id,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            if activities.kind == BattleStage::ArkOdc {
                crate::arkodc::adjust_drops(
                    package,
                    stage,
                    victory_state,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            }
            crate::act55side::adjust_drops(
                package,
                started_at,
                stage,
                victory_state,
                battle_id,
                &mut first_reward_bundles,
                &mut drop_bundles,
                &mut furniture_bundles,
            );
        }
        if let Some(entry) = activities.obsidian_entry {
            obsidian::add_drops(
                entry.edition,
                &stage.stage_id,
                victory_state,
                started_at,
                (seeded_stage_drop(battle_id, &stage.stage_id, 0) % 3) as i64 - 1,
                &mut first_reward_bundles,
                &mut unusual_bundles,
            );
        }
        if let Some(deep_sea) = &activities.deep_sea {
            deep_sea.adjust_drops(stage, victory_state, &mut first_reward_bundles, &mut drop_bundles);
        }
        Ok(Drops {
            first: first_reward_bundles,
            normal: drop_bundles,
            unusual: unusual_bundles,
            additional: additional_bundles,
            furniture: furniture_bundles,
        })
    }
}
