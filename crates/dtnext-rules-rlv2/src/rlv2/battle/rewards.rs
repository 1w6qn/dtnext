use super::super::*;
use dtnext_rules_core::prelude::*;

pub(super) struct RewardPlan<'a> {
    pub theme: &'a str,
    pub stage: &'a str,
    pub zone: i64,
    pub node_index: &'a str,
    pub node_type: i64,
    pub zone_end: bool,
    pub snapshot: &'a Value,
    pub outcome: &'a BattleOutcome,
    pub player: &'a Value,
    pub before_level: i64,
    pub detail: &'a Record<'a>,
    pub victory: bool,
    pub hunt: bool,
    pub hunt_boss: bool,
    pub island: bool,
    pub duel: bool,
    pub sky_battle: bool,
    pub candle_trial: bool,
    pub rogue_4_draw: bool,
    pub rogue_5_draw: bool,
    pub rogue_5_duel: bool,
    pub rogue_5_recall: bool,
    pub rogue_5_base: Option<(i64, i64)>,
    pub rogue_5_loot: (i64, i64),
    pub rogue_1: &'a rogue_1_battle::BattleEffects,
    pub rogue_4_rewards: Vec<Value>,
    pub gold: i64,
}

impl RewardPlan<'_> {
    /// Quote every reward before writing the next pending event. Existing
    /// theme handlers still select in their original order and RNG domains.
    pub(super) fn event(
        self,
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        seq: i64,
        earn: Value,
    ) -> RuleResult<Value> {
        let Self {
            theme,
            stage,
            zone,
            node_index,
            node_type,
            zone_end,
            snapshot,
            outcome,
            player,
            before_level,
            detail,
            victory,
            hunt,
            hunt_boss,
            island,
            duel,
            sky_battle,
            candle_trial,
            rogue_4_draw,
            rogue_5_draw,
            rogue_5_duel,
            rogue_5_recall,
            rogue_5_base,
            rogue_5_loot,
            rogue_1,
            rogue_4_rewards,
            gold,
        } = self;
        let groups: Vec<Value> = if rogue_4_draw {
            rogue_4_rewards
        } else if rogue_5_draw {
            let mut rewards = Vec::new();
            let copper_gift = if let Some(current) = state.get(&["rlv2", "current"]) {
                super::rogue_5_combat::append_gold(
                    pkg,
                    &current,
                    rogue_5_base.map_or(0, |base| base.1),
                    &mut rewards,
                );
                super::rogue_5_copper::battle_drops(pkg, &current, &mut rewards)
            } else {
                None
            };
            rewards.extend(super::rogue_5_combat::duel_rewards(
                state,
                pkg,
                detail,
                snapshot,
                outcome.duel.group,
                false,
                now,
            )?);
            super::rogue_5_combat::tag_rewards(&mut rewards, (0, 0), copper_gift);
            rewards
        } else if !victory {
            Vec::new()
        } else if hunt && !hunt_boss {
            let mut rewards = super::rogue_6_mechanics::hunt_reward(detail, now, stage);
            if gold > 0 {
                rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":"rogue_6_gold","count":gold,"sub":0}]}));
            }
            rewards
        } else if theme == "rogue_6" {
            let scrap_source = match (stage.starts_with("ro6_n_"), hunt, zone, node_type) {
                (true, false, _, 1) => Some("node_battle_normal_scrap"),
                (true, false, _, 2) => Some("node_battle_elite_scrap"),
                (_, false, 1002, 4) => Some("node_battle_boss_scrap"),
                _ => None,
            }
            .filter(|_| !stage.contains("_dlc"));
            let mut rewards = scrap::battle_rewards(scrap_source)?;
            let battle_id = snapshot["battleId"].str_or_empty();
            super::rogue_6_bands::ordinary_battle_rewards(
                detail,
                stage,
                gold,
                now,
                battle_id,
                &mut rewards,
            );
            if let Some(current) = state.get(&["rlv2", "current"]) {
                let hunt_mark = super::rogue_6_relics::HUNT_MARK;
                if snapshot["huntMark"].as_bool() == Some(true) && !has_relic(&current, hunt_mark) {
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":hunt_mark,"count":1,"sub":0}]}));
                }
                super::rogue_6_relics::triggers::battle_drops(
                    pkg,
                    detail,
                    &current,
                    snapshot,
                    stage,
                    node_type,
                    zone,
                    now,
                    &mut rewards,
                )?;
                super::rogue_6_bands::require_geology_reward(state, pkg, &current)?;
            }
            if !hunt {
                super::rogue_6_story::extra_battle_reward(
                    state,
                    detail,
                    stage,
                    island,
                    now,
                    battle_id,
                    &mut rewards,
                );
            }
            if snapshot["fertileHope"].as_bool() == Some(true) {
                if let Some(id) = scrap::random_id(
                    pkg,
                    |_| true,
                    now,
                    &format!("fertile|{}", snapshot["battleId"]),
                ) {
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]}));
                }
            }
            rewards
        } else if theme == "rogue_2" {
            let current = state
                .get(&["rlv2", "current"])
                .or_internal("对局状态缺失")?;
            super::rogue_2_combat::rewards(
                state, pkg, detail, &current, snapshot, node_type, zone, now, outcome,
            )?
        } else if sky_battle {
            let current = state
                .get(&["rlv2", "current"])
                .or_internal("岁兽残识对局缺失")?;
            let mut rewards = super::portal::sky_battle_rewards(
                state,
                detail,
                &current,
                now,
                snapshot["battleId"].str_or_empty(),
            )?;
            super::rogue_5_combat::append_gold(
                pkg,
                &current,
                rogue_5_base.map_or(0, |base| base.1),
                &mut rewards,
            );
            let copper_gift = super::rogue_5_copper::battle_drops(pkg, &current, &mut rewards);
            super::rogue_5_combat::tag_rewards(&mut rewards, rogue_5_loot, copper_gift);
            rewards
        } else if theme == super::rogue_4_mechanics::THEME {
            let battle_id = snapshot["battleId"].str_or_empty();
            let mut rewards = rogue_4_rewards;
            super::battle_reward::append_recruit_ticket_rewards(
                state,
                pkg,
                detail,
                theme,
                now,
                battle_id,
                &mut rewards,
            )?;
            rewards
        } else if theme == "rogue_5" {
            let mut rewards = Vec::new();
            if let Some(current) = state.get(&["rlv2", "current"]) {
                super::rogue_5_combat::append_gold(
                    pkg,
                    &current,
                    rogue_5_base.map_or(0, |base| base.1),
                    &mut rewards,
                );
                if rogue_5_duel {
                    rewards.extend(super::rogue_5_combat::duel_rewards(
                        state,
                        pkg,
                        detail,
                        snapshot,
                        outcome.duel.group,
                        true,
                        now,
                    )?);
                }
            }
            let mut rewards = super::rogue_5_mechanics::battle_rewards(
                detail,
                stage,
                now,
                snapshot["battleId"].str_or_empty(),
                rewards,
            );
            let ordinary = !rogue_5_duel && !candle_trial && !rogue_5_recall && stage != "ro5_dv_5";
            if ordinary {
                super::battle_reward::append_recruit_ticket_rewards(
                    state,
                    pkg,
                    detail,
                    theme,
                    now,
                    snapshot["battleId"].str_or_empty(),
                    &mut rewards,
                )?;
                let key = format!("battle-copper|{}", snapshot["battleId"]);
                let mut rng = SeededRng::new(seed(now, theme, &key));
                let elite = node_type & 2 != 0;
                if elite || (node_type & 1 != 0 && rng_chance(&mut rng, 0.3)) {
                    if let Some((id, _)) =
                        super::rogue_5_copper::stock_coin(detail, now, &key, !elite && zone <= 2)
                    {
                        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                    }
                }
                if elite {
                    let current = state
                        .get(&["rlv2", "current"])
                        .or_internal("界园对局缺失")?;
                    let pool = super::rogue_5_mechanics::relic_pool(state, detail, &current, false);
                    let config = active_pool_config(state, theme)?;
                    if let Some(index) =
                        pool_index(&mut rng, &pool, config.as_ref(), PoolKind::ItemRelic)
                    {
                        let id = &pool[index];
                        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                    }
                }
            }
            let copper_gift = if ordinary || rogue_5_duel {
                state.get(&["rlv2", "current"]).and_then(|current| {
                    super::rogue_5_copper::battle_drops(pkg, &current, &mut rewards)
                })
            } else {
                None
            };
            super::rogue_5_combat::tag_rewards(&mut rewards, rogue_5_loot, copper_gift);
            rewards
        } else if theme == "rogue_1" {
            super::rogue_1_battle::battle_rewards(
                state, pkg, detail, snapshot, rogue_1, node_type, zone_end, now,
            )?
        } else {
            let mut rewards = Vec::new();
            if theme == super::rogue_3_story::THEME && stage == "ro3_ev_8" {
                rewards.push(json!({"index":0,"done":0,"items":[{"id":super::rogue_3_story::FLUID,"count":1,"sub":0}]}));
            }
            let mut ordinary_rewards = true;
            if theme == "rogue_3" {
                let current = state
                    .get(&["rlv2", "current"])
                    .or_internal("对局状态缺失")?;
                let battle_id = snapshot["battleId"].str_or_empty();
                let levels =
                    player["property"]["level"].as_i64().unwrap_or(before_level) - before_level;
                super::rogue_3_modes::level_rewards(
                    detail,
                    &current,
                    battle_id,
                    now,
                    levels,
                    &mut rewards,
                );
                for items in super::rogue_3_chaos::battle_rewards(
                    state, pkg, detail, &current, node_type, zone, battle_id, now,
                )? {
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
                }
                let node = super::rogue_3_chaos::battle_node(
                    state,
                    &current["map"],
                    &zone.to_string(),
                    node_index,
                );
                if let Some(node) = node {
                    for item in rewards
                        .iter_mut()
                        .filter_map(|group| group["items"].as_array_mut())
                        .flatten()
                    {
                        let count = super::rogue_3_totem::scale_node_reward(
                            pkg,
                            &node,
                            item["id"].str_or_empty(),
                            item["count"].i64_or_zero(),
                        );
                        item["count"] = json!(count);
                    }
                    for item in super::rogue_3_totem::node_effect_rewards(pkg, &node, now) {
                        rewards.push(json!({"index":rewards.len(),"done":0,"items":[item]}));
                    }
                }
                let investigation = super::rogue_3_modes::investigation(&current);
                if investigation.is_some() && node_type & 4 != 0 {
                    super::rogue_3_modes::boss_tools(
                        pkg,
                        detail,
                        &current,
                        battle_id,
                        now,
                        &mut rewards,
                    );
                }
                ordinary_rewards = matches!(investigation, None | Some(2));
                if matches!(investigation, None | Some(3)) && outcome.totem_box_gold() > 0 {
                    let index = rewards.len().min(1);
                    rewards.insert(index, json!({"index":index,"done":0,"items":[{"id":"rogue_3_gold","count":outcome.totem_box_gold(),"sub":0}],"exDrop":1}));
                    for (index, reward) in rewards.iter_mut().enumerate().skip(index + 1) {
                        reward["index"] = json!(index);
                    }
                }
            }
            if ordinary_rewards && !duel && !candle_trial {
                super::battle_reward::append_recruit_ticket_rewards(
                    state,
                    pkg,
                    detail,
                    theme,
                    now,
                    snapshot["battleId"].str_or_empty(),
                    &mut rewards,
                )?;
            }
            rewards
        };
        Ok(pending_event(
            "BATTLE_REWARD",
            seq,
            json!({"battleReward":{
                "earn":earn, "rewards":groups, "show":if theme=="rogue_1" {"2"} else {"1"}, "state":0,
            }}),
        ))
    }
}
