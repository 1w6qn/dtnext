//! Activity effects on the earned drops and trust of a settled battle.

pub mod drops {
    use dtnext_rules_core::prelude::*;
    use super::super::super::{compatibility, drop_patterns};
    use super::super::SharedStage;
    use super::super::{crystal_arrow, obsidian, volcano, Battle, BattleStage, StandardBattleFinishOutcome};
    use crate::act20side::battle as cart;
    use crate::act46side::battle as snow_mountain;
    use crate::activity_checkin::year5;
    use crate::grant::grant_rewards;
    use dtnext_rules_core::item::refund_ap;
    use dtnext_rules_core::stage::COMPLETE_STATE;

    /// 首通候选和主线信赖加成均依赖关卡进度写入前的状态。
    pub(in super::super::super) struct Rewards<'a> {
        first: Vec<RewardBundle>,
        charged: i64,
        pub(in super::super) year5_drops: Option<Record<'a>>,
        pub(in super::super) main_buff: Option<crate::mission::main_buff::FavorBonus>,
        pub(in super::super) mainline_bp: crate::mainline_bp::BattleBonus,
    }

    #[derive(Clone, Copy)]
    pub(crate) struct DropRound<'a> {
        pub package: &'a Package,
        pub stage: &'a super::super::StandardBattleStage,
        pub started_at: i64,
        pub rank: i64,
        pub ap_charged: i64,
    }

    #[derive(Default)]
    pub(crate) struct Drops {
        pub first: Vec<RewardBundle>,
        pub normal: Vec<RewardBundle>,
        pub unusual: Vec<RewardBundle>,
        pub additional: Vec<RewardBundle>,
        pub furniture: Vec<RewardBundle>,
    }

    impl<'a> Battle<'a> {
        pub(in super::super::super) fn prepare_rewards(&self, charged: i64) -> Rewards<'a> {
            let activities = &self.activities;
            let (package, started_at) = (activities.package, activities.started_at);
            let stage = self.stage;
            let mut first_reward_bundles = stage.first_rewards.clone();
            let year5_drops = (!self.stage.is_campaign() && stage.zone_id == year5::ZONE_ID)
                .then(|| year5::stages::temporary_drops(package, &stage.stage_id, started_at))
                .flatten();
            crate::mainss::first_rewards(package, &stage.stage_id, started_at, &mut first_reward_bundles);
            Rewards {
                first: first_reward_bundles,
                charged,
                year5_drops,
                main_buff: None,
                mainline_bp: Default::default(),
            }
        }

        pub(in super::super::super) fn before_progress(
            &self,
            state: &mut PlayerState,
            outcome: &mut StandardBattleFinishOutcome,
            rewards: &mut Rewards<'_>,
        ) -> RuleResult {
            let activities = &self.activities;
            let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
            let stage = self.stage;
            if let Some(settlement) = &activities.interlock {
                outcome.ap_fail_return = settlement.refund.min(rewards.charged);
                outcome.interlock = settlement.drops.clone();
                if outcome.ap_fail_return > 0 {
                    refund_ap(state, Some(package), now, outcome.ap_fail_return)?;
                }
                let points = settlement.trial_points();
                if points > 0 {
                    let reward = RewardBundle::new(crate::multiplayer::interlock::POINT, points, "ACTIVITY_ITEM");
                    if crate::multiplayer::interlock::grant_points(state, Some(package), now, &reward)? {
                        outcome.evidence.trial_points = Some(reward);
                    }
                }
            }
            rewards.main_buff = if outcome.campaign {
                None
            } else {
                crate::mission::main_buff::battle_bonus(state, package, started_at, stage)
            };
            Ok(())
        }

        pub(in super::super::super) fn grant_rewards(
            &self,
            state: &mut PlayerState,
            outcome: &mut StandardBattleFinishOutcome,
            rewards: &mut Rewards<'_>,
            total_won_ap: i64,
            runs: i64,
            first_pass: bool,
            linked: &compatibility::Links,
            drop_patterns: Option<&drop_patterns::DropPatterns>,
        ) -> RuleResult {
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
            if !outcome.campaign && rank_passed(victory_state) {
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
                let rolled = self.roll_round(state, outcome, battle_id, rewards, drop_patterns)?;
                if round == 0 {
                    drops.first = rolled.first;
                }
                drops.normal.extend(rolled.normal);
                drops.unusual.extend(rolled.unusual);
                drops.additional.extend(rolled.additional);
                drops.furniture.extend(rolled.furniture);
            }
            if activities.mainss() && rank_passed(victory_state) {
                if let Some(plot) = crate::mainss::plot_reward(
                    state, package, &stage.stage_id, started_at, &self.report["battleData"]["stats"],
                ) {
                    drops.unusual.push(plot);
                    outcome.mainss = true;
                }
            }
            if outcome.first_clear && activities.shared == SharedStage::Retro {
                crate::act9d0::retro_pass::record_clear(state, package, &stage.stage_id, started_at)?;
            }
            if let Some(settlement) = &activities.interlock {
                settlement.rewards(victory_state, &mut drops.first, &mut drops.unusual);
            }
            if !outcome.first_clear { drops.first.clear(); }
            if first_pass { drops.first.extend(stage.first_pass_rewards.iter().cloned()); }
            for lower in &linked.stages {
                let stage_id = &lower.stage_id;
                let before = crate::combat::stage_progress::inherit_rating(state, stage_id, victory_state)?;
                for unlocked in crate::combat::stage_progress::on_stage_clear(state, package, stage_id, victory_state, now)? {
                    if !outcome.unlock_stages.contains(&unlocked) {
                        outcome.unlock_stages.push(unlocked);
                    }
                }
                if victory_state == COMPLETE_STATE && before < COMPLETE_STATE {
                    let first = drops.first.len();
                    drops.first.extend(lower.first_rewards.iter().cloned());
                    crate::mainss::first_rewards(package, stage_id, started_at, &mut drops.first[first..]);
                }
                if !rank_passed(before) {
                    drops.first.extend(lower.first_pass_rewards.iter().cloned());
                }
                if linked.first_only {
                    continue;
                }
                // 付费兼容环境各自抽取一次，代理记录仅属于所选难度。
                let (normal, unusual, additional, furniture) = drop_patterns::stage_drops(
                    drop_patterns, package, lower, self.battle_id, started_at, outcome,
                )?;
                drops.normal.extend(normal);
                drops.unusual.extend(unusual);
                drops.additional.extend(additional);
                drops.furniture.extend(furniture);
            }
            if !drops.first.is_empty() {
                if drops.first.iter().any(|reward| reward.count <= 0) {
                    outcome.drop_coverage.get_or_insert_with(Default::default).unavailable += 1;
                    drops.first.retain(|reward| reward.count > 0);
                }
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
        ) -> RuleResult<Drops> {
            let activities = &self.activities;
            let (package, started_at, now) = (activities.package, activities.started_at, activities.now);
            let stage = self.stage;
            let victory_state = self.rank;
            let ap_charged = rewards.charged;
            let round = DropRound { package, stage, started_at, ap_charged, rank: victory_state };
            let (normal, unusual, additional, furniture) = if outcome.campaign || !outcome.override_rewards.is_empty() {
                Default::default()
            } else {
                drop_patterns::stage_drops(drop_patterns, package, stage, battle_id, started_at, outcome)?
            };
            let mut drops = Drops { first: std::mem::take(&mut rewards.first), normal, unusual, additional, furniture };
            if !outcome.campaign {
                crate::activities::shared::apply_native_settlement(round, &mut drops)?;
            }
            if rewards.year5_drops.is_some() && victory_state == COMPLETE_STATE && ap_charged > 0
                && year5::stages::repeat_tokens(package, stage)
            {
                // 兼容作战的理智已包含关联环境，只按本轮实扣总数发一次。
                drops.unusual.push(RewardBundle::new(year5::COIN_ID, ap_charged, "ACTIVITY_ITEM"));
            }
            if !outcome.campaign {
                if victory_state == COMPLETE_STATE {
                    outcome.mainss |= crate::mainss::repeat_rewards(
                        state, package, stage, started_at, ap_charged, &mut drops.unusual,
                    );
                }
                if crate::story_collection::entered(state) {
                    outcome.story_collection |= crate::story_collection::adjust_drops(round, &mut drops);
                }
                if stage.stage_id == crate::MAIN_ENTRY
                    && crate::story_collection::has_open_rewards(package, now)
                {
                    crate::story_collection::refresh(state, package, now)?;
                    outcome.story_collection = true;
                }
                crate::act35side::adjust_drops(round, &mut drops);
                crate::act38side::adjust_drops(round, &mut drops);
                crate::act44side::adjust_drops(round, &mut drops);
                snow_mountain::adjust_drops(round, &mut drops);
                if rank_passed(victory_state)
                    && !matches!(activities.shared, SharedStage::Retro | SharedStage::DefaultActivity)
                {
                    crate::act9d0::require_battle_coins(package, stage, started_at, outcome.first_clear, Some(victory_state))?;
                }
                crate::act13d5::adjust_drops(round, &mut drops);
                match activities.shared {
                    SharedStage::Retro => {}
                    SharedStage::DefaultActivity => crate::default_activity::adjust_drops(round, &mut drops),
                    _ => crate::act9d0::adjust_drops(round, &mut drops),
                }
                crate::act29side::adjust_stage_drops(round, &mut drops);
                crystal_arrow::adjust_drops(round, &mut drops);
                crate::act11d0::adjust_drops(round, &mut drops);
                if activities.kind == BattleStage::Act19Side {
                    crate::act19side::adjust_drops(round, &mut drops);
                }
                crate::act12side::adjust_drops(round, &mut drops, self.dossoles_id);
                crate::act13side::battle::adjust_stage_drops(round, &mut drops);
                cart::adjust_drops(round, &mut drops);
                crate::act21side::economy::adjust_drops(round, &mut drops);
                crate::act25side::content::adjust_drops(round, &mut drops);
                crate::act45side::adjust_drops(round, &mut drops);
                volcano::adjust_drops(round, &mut drops);
                if activities.kind == BattleStage::Act36Side {
                    crate::act36side::adjust_drops(round, &mut drops);
                }
                if let Some(gunsmith) = &activities.gunsmith {
                    gunsmith.adjust_drops(round, &mut drops);
                }
                crate::act54side::DROP_RULE.apply(round, &mut drops);
                if activities.kind == BattleStage::ArkOdc {
                    crate::arkodc::adjust_drops(round, &mut drops);
                }
                crate::act55side::DROP_RULE.apply(round, &mut drops);
            }
            if let Some(entry) = activities.obsidian_entry {
                obsidian::authored_repeat_drops(round, entry.edition, &mut drops.unusual);
            }
            if let Some(deep_sea) = &activities.deep_sea {
                deep_sea.adjust_drops(round, &mut drops);
            }
            Ok(drops)
        }
    }
}

pub mod favor {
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
}
