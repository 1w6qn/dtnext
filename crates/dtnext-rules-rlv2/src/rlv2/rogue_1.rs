pub(super) mod battle;
pub(crate) mod endings;
pub(crate) mod opening;

pub(in crate::rlv2) mod battle_start {
    use crate::rlv2::battle::policy::start::*;
    use crate::rlv2::{battle::setup::FailureProtection, development, rogue_1::{battle, endings}};

    pub(in crate::rlv2) struct Rogue1;

    impl StartRules for Rogue1 {
        fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
            loadout.runes.extend(development::rogue_1_battle_runes(p.state, p.pkg));
            Ok(())
        }
        fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
            monthly::visit_node(p.state, p.pkg, p.kind);
            battle::move_resources(p.state, p.pkg, p.current, p.player, p.fight.zone, true)?;
            let node = p.map["zones"][p.fight.zone.to_string()]["nodes"].get(p.fight.node);
            capsule(p.state, p.pkg, p.detail, p.current, p.player, p.fight, node, 0)
        }
        fn queued_ready(&self, p: &mut QueuePhase<'_, '_>, index: usize) -> RuleResult {
            let mut current = p.state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
            let node = p.map["zones"][p.fight.zone.to_string()]["nodes"].get(p.fight.node);
            capsule(p.state, p.pkg, p.detail, &mut current, p.player, p.fight, node, index)
        }
    }

    fn capsule(
        state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &mut Value,
        player: &mut Value, fight: &Start<'_>, node: Option<&Value>, index: usize,
    ) -> RuleResult {
        let mut payload = player["pending"][index]["content"]["battle"].take();
        battle::start(pkg, current, player, detail, fight.stage, fight.scope.scope(), &mut payload, fight.scope.battle(fight.stage, "loadout") as i64);
        if endings::stage_ending(current, fight.zone, fight.stage).is_none()
            && FailureProtection::at(pkg, detail, current, "rogue_1", fight.stage, node, false).is_some()
        {
            payload["isFailProtect"] = json!(true);
        }
        player["pending"][index]["content"]["battle"] = payload;
        state.set_value(&["rlv2", "current", "buff", "capsule"], current["buff"]["capsule"].take())?;
        Ok(())
    }
}

pub(in crate::rlv2) mod battle_finish {
    use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{battle::{experience, setup::FailureProtection}, content::{self, RogueTables}, rogue_1::{battle, endings, opening}};

    pub(in crate::rlv2) struct Rogue1;
    impl FinishRules for Rogue1 {
        fn scored_slot(&self, b: &FinishInput<'_>, r: &Resolution) -> Option<&'static str> {
            b.cleared_slot(r, false)
        }
        fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            let ending = state.get(&["rlv2", "current"])
                .and_then(|current| endings::stage_ending(&current, b.zone, b.stage)).map(str::to_owned);
            Ok(Verdict { final_battle: ending.is_some(), ending, ..Verdict::default() })
        }
        fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
            let fx = battle::finish(p.state, p.player, &p.battle.started["content"]["battle"], p.battle.snapshot, p.battle.outcome, r.victory)?;
            r.damage = (fx.shield_loss, fx.hp_loss).into();
            r.victory &= !fx.lethal;
            if fx.hp_reward > 0 { r.hp_gain = fx.hp_reward; }
            r.capsule = fx.capsule;
            r.boxes = fx.boxes;
            run_counter_add(p.state, &["enemyEscapes"], p.battle.outcome.leaked_enemies);
            Ok(())
        }
        fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
            let b = p.battle;
            if !r.victory && !r.protected && !r.verdict.final_battle && b.outcome.played_out() {
                if let (Some(detail), Some(current)) = (p.pkg.rogue_detail(b.theme), p.state.get(&["rlv2", "current"])) {
                    if let Some(effect) = FailureProtection::at(p.pkg, &detail, &current, b.theme, b.stage, b.node, false) {
                        r.hp_gain = r.hp_gain.saturating_add(effect.consume(p.state, p.player)?);
                        r.protected = true;
                    }
                }
            }
            if r.victory && b.outcome.played_out()
                && p.pkg.enum_name("enum__Torappu_RoguelikeEventType", b.kind) == Some("BATTLE_ELITE")
            {
                if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                    if crate::rlv2::battle::layers::advance(p.pkg, &mut current, b.theme, "layer_zone_in_up_elite_down", |_, buff| {
                        buff.num("down_layer").map(|n| -(n as i64))
                    }) {
                        p.state.save_part(crate::rlv2::common::RunSection::Inventory, &current["inventory"])?;
                    }
                }
            }
            Ok(())
        }
        fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, perfect: bool) -> RuleResult<Experience> {
            let b = p.battle;
            let mut bonuses = Vec::new();
            if let Some(current) = p.state.get(&["rlv2", "current"]) {
                bonuses.push(if matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "EASY")) {
                    experience::paid(p.state, p.pkg, &current, b.theme).into_iter().sum()
                } else { 0 });
                let detail = p.pkg.rogue_detail(b.theme);
                let mut node_bonuses = Vec::new();
                let boss = b.kind & 4 != 0;
                for (slot, buffs) in content::active_relic_buffs(p.pkg, &current, b.theme) {
                    let factors: Vec<_> = buffs.iter().filter(|buff| {
                        boss && buff.key == "node_extra_exp" && buff.label_value("node") == Some("BATTLE_BOSS")
                    }).filter_map(|buff| buff.num("ratio")).collect();
                    let override_factor = detail.as_ref()
                        .and_then(|detail| current["inventory"]["relic"][slot]["id"].as_str()
                            .and_then(|id| detail.dict_record("Items", id)))
                        .and_then(|item| item.str("Usage"))
                        .and_then(|text| crate::rlv2::difficulty_effects::number_after(
                            text, "险路恶敌中获得的指挥经验变为", "倍",
                        ));
                    // A replacement in the item's own text overrides only that
                    // item's normal penalty. Unrelated modifiers still multiply.
                    let replaces_own_penalty = override_factor.is_some_and(|factor| {
                        factors.iter().any(|ratio| (1.0 + ratio - factor as f64).abs() < 0.0001)
                    });
                    bonuses.extend(buffs.iter()
                        .filter(|buff| buff.key == "up_reward" && buff.label_value("id") == Some("rogue_1_exp"))
                        .filter_map(|buff| buff.num("up"))
                        .filter(|up| !replaces_own_penalty || *up >= 0.0)
                        .map(|up| (up * 100.0).round() as i64));
                    node_bonuses.extend(factors.into_iter().map(|ratio| (ratio * 100.0).round() as i64));
                }
                bonuses.extend(node_bonuses);
            } else { bonuses.push(0); }
            if r.capsule == 3 { bonuses.push(100); }
            let base = battle::base_rewards(b.stage, b.zone, b.kind, perfect).map(|(exp, _)| exp);
            Ok(Experience { base, bonuses })
        }
        fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, _property: &Value, earn: &Value, _before: i64) -> RuleResult {
            run_counter_add(p.state, &["hopeGained"], earn["populationMax"].i64_or_zero());
            run_counter_add(p.state, &["phantomExp"], earn["exp"].i64_or_zero());
            Ok(())
        }
        fn reward_ready(&self, p: &mut BattlePhase<'_, '_, '_>) {
            opening::refresh_mission(p.state, p.pkg, p.player);
        }
        fn summary_mission(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> {
            opening::refresh_mission(p.state, p.pkg, p.player);
            Ok(true)
        }
    }

    impl RewardRules for Rogue1 {
        fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let b = p.battle;
            let r = p.result;
            let fx = battle::BattleEffects {
                capsule: r.capsule, boxes: r.boxes, shield_loss: r.damage.shield, hp_loss: r.damage.hp,
                lethal: false, hp_reward: r.hp_gain,
            };
            battle::battle_rewards(p.state, p.pkg, p.detail, b.snapshot, &fx, b.kind, b.zone_end, b.reward_seed())
        }
        fn show(&self) -> &'static str { "2" }
    }
}
