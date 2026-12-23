use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use super::*;

pub(in crate::rlv2) struct BandPlan {
    pub pending: PendingQueue,
    pub choice_key: String,
    pub item: String,
    pub count: i64,
}

impl BandPlan {
    pub(in crate::rlv2) fn select(
        player: &Value,
        topic: Topic,
        selection: &str,
    ) -> RuleResult<Option<Self>> {
        let order = topic.profile().band_order;
        if order == BandOrder::GridOpening {
            RuleError::reject_if(
                !player["pending"].is_array(),
                "请先完成当前黑流树海开局步骤",
            )?;
        }
        let mut pending = PendingQueue::from_player(player);
        let Some((position, offer)) = pending.find_kind(EventKind::GameInitRelic) else {
            return Ok(None);
        };
        if position != 0 {
            match order {
                BandOrder::RequireFront => {
                    return Err(RuleError::bad_request("请先完成当前古堡开局步骤"))
                }
                BandOrder::GridOpening => {
                    return Err(RuleError::bad_request("请先完成当前黑流树海开局步骤"))
                }
                BandOrder::WaitForFront => return Ok(None),
                BandOrder::Any => {}
            }
        }
        let Some((key, item)) = crate::rlv2::opening::resolve_initial_relic(offer, selection)
        else {
            return Ok(None);
        };
        let Some(id) = item.field_str("id").filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let choice_key = key.to_owned();
        let id = id.to_owned();
        let count = item.field_i64("count").unwrap_or(1);
        pending.events_mut().remove(position);
        Ok(Some(Self {
            pending,
            choice_key,
            item: id,
            count,
        }))
    }
}

use crate::rlv2::buffs::{OpeningEffect, Phase, View};
use crate::rlv2::exploration::{set_vision_value, vision_max, vision_value};
use crate::rlv2::runtime::{pending::PendingQueue, profile::BandOrder};

mod hooks {
    use super::*;
    use crate::rlv2::buffs::{EffectQuery, Stack};

    pub(in crate::rlv2::runtime::opening) const ROGUE_1: BandRules = BandRules {
        hp_cover: HpCover::CurrentAndMax,
        ..DEFAULT
    };
    pub(in crate::rlv2::runtime::opening) const ROGUE_2: BandRules = BandRules {
        hp_cover: HpCover::Current,
        reward: Some(reward_relic_or_life),
        ..DEFAULT
    };
    pub(in crate::rlv2::runtime::opening) const ROGUE_3: BandRules = BandRules {
        hp_cover: HpCover::Current,
        reward: Some(count_totem_rewards),
        max_vision: Some(rogue_3_chaos::effective_vision_max),
        after_buffs: Some(draw_totems),
        ..DEFAULT
    };
    pub(in crate::rlv2::runtime::opening) const ROGUE_4: BandRules = BandRules {
        training: false,
        immediate_rewards: false,
        publish: Some(publish_relic_effects),
        ..DEFAULT
    };
    pub(in crate::rlv2::runtime::opening) const ROGUE_5: BandRules = BandRules {
        hp_cover: HpCover::Current,
        reward: Some(reward_stash_capacity),
        publish: Some(publish_rogue_5_band),
        ..DEFAULT
    };
    pub(in crate::rlv2::runtime::opening) const ROGUE_6: BandRules = BandRules {
        choose: Some(rogue_6_opening::choose_band),
        ..DEFAULT
    };

    fn reward_relic_or_life(
        state: &mut PlayerState,
        pkg: &Package,
        grant: &mut BandGrant,
        id: &str,
        count: i64,
        now: i64,
    ) -> RuleResult<bool> {
        if id == "rogue_2_hpmax" {
            for key in ["max", "current"] {
                let before = grant.property["hp"][key].i64_or_zero();
                grant.property["hp"][key] = json!(before.saturating_add(count));
            }
        } else if id == rogue_2_combat::SURVIVOR_CONTRACT {
            let mut current = json!({"inventory": grant.inventory.take()});
            add_inventory_relic(&mut current, id, now);
            rogue_2_combat::update_battle_layers(pkg, &mut current, None);
            grant.inventory = current["inventory"].take();
            if let Some(current) = state.get(&["rlv2", "current"]) {
                crate::rlv2::economy::RewardSource::Band.record_challenge(pkg, &current, &mut grant.player, "RELIC", count);
                if count > 0 && pkg.rogue_detail("rogue_2").is_some_and(|detail| {
                    content::roguelike_item_type(pkg, &detail, id).as_deref() == Some("RELIC")
                }) {
                    monthly::note_inventory_gain(state, pkg, &current["game"], "RELIC", 1)?;
                }
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn count_totem_rewards(
        _: &mut PlayerState,
        _: &Package,
        grant: &mut BandGrant,
        id: &str,
        count: i64,
        _: i64,
    ) -> RuleResult<bool> {
        if id != "pool_all_totem" {
            return Ok(false);
        }
        grant.deferred_count = grant.deferred_count.saturating_add(count);
        Ok(true)
    }

    fn draw_totems(
        state: &mut PlayerState,
        pkg: &Package,
        grant: &mut BandGrant,
        band: &str,
        now: i64,
    ) -> RuleResult {
        if grant.deferred_count <= 0 {
            return Ok(());
        }
        let game = state.run_part(RunSection::Game).unwrap_or_default();
        let mut current = json!({
            "game":game, "player":grant.player.take(), "inventory":grant.inventory.take(), "module":grant.module.take(),
        });
        let extra_required = current["game"]["mode"] == "CHALLENGE"
            && current["game"]["predefined"]
                .as_str()
                .and_then(|id| pkg.rogue_detail("rogue_3")?.dict_record("Challenges", id))
                .is_some_and(|row| {
                    dtnext_data::record::strings(row.list("ChallengeConditionDes")).any(|line| {
                        line.split('，')
                            .any(|clause| clause == "初始获得额外密文板")
                    })
                });
        let extra = if extra_required {
            View::for_run(pkg, &current)
                .with_band(band)
                .active(Phase::Opening)
                .amount(EffectQuery::new(
                    "rogue_3.extraOpeningTotems",
                    "value",
                    Stack::Sum,
                ))
                .filter(|n| *n > 0.0 && n.fract() == 0.0)
                .or_bad_request("该调查需要额外初始密文板，当前规则未提供数量")? as i64
        } else {
            0
        };
        for slot in 0..grant.deferred_count.saturating_add(extra) {
            if let Some(id) = rogue_3_chaos::random_totem(&current, pkg, &format!("open-band-{slot}")) {
                battle_reward::gain_rogue_3_totem(state, pkg, &mut current, &id, now)?;
            }
        }
        grant.player = current["player"].take();
        grant.inventory = current["inventory"].take();
        grant.module = current["module"].take();
        Ok(())
    }

    fn reward_stash_capacity(
        _: &mut PlayerState,
        pkg: &Package,
        grant: &mut BandGrant,
        id: &str,
        count: i64,
        _: i64,
    ) -> RuleResult<bool> {
        if !id.ends_with("_stash_recruit_limit") {
            return Ok(false);
        }
        if let Some(detail) = pkg.rogue_detail("rogue_5") {
            training_effects::adjust_stash(&detail, &mut grant.inventory, count)?;
        }
        Ok(true)
    }

    fn publish_relic_effects(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        mut grant: BandGrant,
        band: &str,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let detail = pkg
            .rogue_detail("rogue_4")
            .or_internal("缺少萨卡兹主题数据")?;
        let mut current = rogue_4_mechanics::current(state)?;
        current["inventory"] = grant.inventory;
        current["module"] = grant.module;
        current["troop"] = grant.troop;
        let pushes = rogue_4_relics::on_gain(
            state,
            pkg,
            &detail,
            &mut current,
            &mut grant.player,
            band,
            now,
        )?;
        current["player"] = grant.player;
        rogue_4_mechanics::write_current(state, current)?;
        Ok(pushes)
    }

    /// Coins and the number drawn come from the selected band's same opening
    /// rows when the first money box is created. Other authored items are awarded
    /// in this transaction, before the recruit or first-floor event can be used.
    fn publish_rogue_5_band(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        mut grant: BandGrant,
        band: &str,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        const THEME: &str = "rogue_5";
        let detail = pkg.rogue_detail(THEME).or_internal("缺少界园主题数据")?;
        let mut current = common::require_current(state)?;
        current["inventory"] = grant.inventory;
        current["module"] = grant.module;
        current["troop"] = grant.troop;
        current["player"] = grant.player.clone();
        let mut pushes = Vec::new();
        let active = View::new(THEME).with_package(pkg).with_band(band).selected(Phase::Opening);
        let rewards = RunRewards::new(pkg, THEME, &detail, now);
        for effect in active.opening() {
            let OpeningEffect::ImmediateReward { id, count } = effect else { continue };
            if count <= 0 { continue; }
            match content::roguelike_item_type(pkg, &detail, id).as_deref() {
                Some("RELIC" | "LEGACY" | "DIVINATION_KIT") => {
                    pushes.extend(rewards.give(state, &mut grant.player, &mut current, id, count)?);
                }
                Some("FEATURE") if View::new(THEME).with_package(pkg)
                    .definition(Phase::EnterFloor, id).rows("node_finish_all_reward").next().is_some() =>
                {
                    // FEATURE is not a counted collectible; its retained buff does
                    // use the relic-slot protocol for sky node completion.
                    if !has_relic(&current, id) {
                        add_inventory_relic(&mut current, id, now);
                    }
                }
                _ => {}
            }
        }
        recruit_effects::freeze_tactical_upgrades(state, pkg, band)?;
        state.save_part(RunSection::Player, grant.player)?;
        state.save_present(&current, &[RunSection::Inventory, RunSection::Module, RunSection::Troop, RunSection::Buff])?;
        Ok(pushes)
    }
}
pub(super) use hooks::{ROGUE_1, ROGUE_2, ROGUE_3, ROGUE_4, ROGUE_5, ROGUE_6};

type ChooseBand = fn(&mut PlayerState, &crate::Context<'_>, i64, &str) -> RuleResult<Vec<Value>>;
type Reward = fn(&mut PlayerState, &Package, &mut BandGrant, &str, i64, i64) -> RuleResult<bool>;
type AfterBuffs = fn(&mut PlayerState, &Package, &mut BandGrant, &str, i64) -> RuleResult;
type Publish =
    fn(&mut PlayerState, &crate::Context<'_>, BandGrant, &str, i64) -> RuleResult<Vec<Value>>;

#[derive(Clone, Copy)]
enum HpCover {
    Ignore,
    Current,
    CurrentAndMax,
}

pub(super) struct BandRules {
    choose: Option<ChooseBand>,
    hp_cover: HpCover,
    training: bool,
    immediate_rewards: bool,
    reward: Option<Reward>,
    max_vision: Option<fn(&Package, &Value) -> i64>,
    after_buffs: Option<AfterBuffs>,
    publish: Option<Publish>,
}

pub(super) const DEFAULT: BandRules = BandRules {
    choose: None,
    hp_cover: HpCover::Ignore,
    training: true,
    immediate_rewards: true,
    reward: None,
    max_vision: None,
    after_buffs: None,
    publish: None,
};

struct BandGrant {
    player: Value,
    inventory: Value,
    module: Value,
    troop: Value,
    property: Value,
    deferred_count: i64,
}

pub(in crate::rlv2) fn choose_band(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|state, pkg, now| {
        let theme = common::require_playable_theme(state, pkg)?;
        let topic = Topic::parse(&theme).or_bad_request("当前主题没有可用的开局配方")?;
        let rules = topic.profile().opening.band;
        if let Some(choose) = rules.choose {
            return choose(state, pkg, now, select);
        }
        let pool = active_pool_config(state, &theme)?;
        let player = common::require_player(state)?;
        let Some(BandPlan {
            pending,
            choice_key,
            item,
            count,
        }) = BandPlan::select(&player, topic, select)?
        else {
            return Ok(Vec::new());
        };
        let draw = crate::rlv2::random::RunRandom::load(state)?.derive(
            crate::rlv2::random::RngDomain::Opening, &["band", &item, &choice_key],
        );
        let id = pick_band_grant(pkg, &theme, &item, draw, pool.as_ref());
        let mut inventory = state
            .run_part(RunSection::Inventory)
            .unwrap_or_else(|| json!({"relic": {}, "recruit": {}}));
        let mut relics = inventory.field_object("relic").cloned().unwrap_or_default();
        let index = next_slot_index(relics.keys(), "r_", 0);
        relics.insert(
            index.clone(),
            json!({"index": index, "id": id, "count": count, "ts": now}),
        );
        if let Some(obj) = inventory.as_object_mut() {
            obj.insert("relic".into(), Value::Object(relics));
        }
        let mut troop = state
            .run_part(RunSection::Troop)
            .unwrap_or_else(|| json!({"chars": {}}));
        if rules.training {
            training_effects::apply_band(state, pkg, &theme, &id, &mut troop)?;
        }
        let property = player.get("property").cloned().unwrap_or_else(|| json!({}));
        let module = state.run_part(RunSection::Module).unwrap_or_else(|| json!({}));
        let mut grant = BandGrant {
            player,
            inventory,
            module,
            troop,
            property,
            deferred_count: 0,
        };
        let effects = View::new(&theme)
            .with_package(pkg)
            .with_band(&id)
            .selected(Phase::Opening);
        let detail = pkg.rogue_detail(&theme).or_internal("当前主题开局数据缺失")?;
        let hp_id = crate::rlv2::economy::NativeResource::Hp.id(&detail);
        let vision_id = (theme == "rogue_3").then(|| detail.table("GameConst")
            .and_then(|row| row.nonempty_str("KeyItemId"))).flatten();
        for effect in effects.opening() {
            match effect {
                OpeningEffect::SetDice { id } => {
                    let mut dice = grant
                        .module
                        .field_object("dice")
                        .cloned()
                        .unwrap_or_default();
                    dice.insert("id".into(), json!(id));
                    dice.entry("count".to_owned()).or_insert_with(|| json!(1));
                    if let Some(obj) = grant.module.as_object_mut() {
                        obj.insert("dice".into(), Value::Object(dice));
                    }
                }
                OpeningEffect::LevelLimitUp { delta } => {
                    let cur = grant.property.field_i64("maxLevel").unwrap_or(10);
                    if let Some(obj) = grant.property.as_object_mut() {
                        obj.insert("maxLevel".into(), json!(cur + delta));
                    }
                }
                OpeningEffect::ItemCover { id, count } if Some(id) == hp_id => match rules.hp_cover {
                    HpCover::Ignore => {}
                    HpCover::Current => grant.property["hp"]["current"] = json!(count),
                    HpCover::CurrentAndMax => {
                        grant.property["hp"] = json!({"current":count,"max":count})
                    }
                },
                OpeningEffect::ImmediateReward { id, count } if rules.immediate_rewards => {
                    if let Some(reward) = rules.reward {
                        if reward(state, pkg, &mut grant, id, count, now)? {
                            continue;
                        }
                    }
                    if Some(id) == vision_id {
                        let cap = match rules.max_vision {
                            Some(max) => Some(max(pkg, &grant.inventory)),
                            None => vision_max(pkg, &theme),
                        };
                        let value = vision_value(&grant.module).saturating_add(count);
                        set_vision_value(&mut grant.module, value, cap);
                    } else {
                        apply_resource_gain(&mut grant.property, &detail, id, count);
                    }
                }
                _ => {}
            }
        }
        if let Some(after) = rules.after_buffs {
            after(state, pkg, &mut grant, &id, now)?;
        }
        if let Some(obj) = grant.player.as_object_mut() {
            obj.insert("property".into(), grant.property.take());
            pending.install(&mut grant.player);
        }
        if let Some(publish) = rules.publish {
            return publish(state, pkg, grant, &id, now);
        }
        recruit_effects::freeze_tactical_upgrades(state, pkg, &id)?;
        state.save_part(RunSection::Player, grant.player)?;
        state.save_part(RunSection::Inventory, grant.inventory)?;
        state.save_part(RunSection::Module, grant.module)?;
        state.save_part(RunSection::Troop, grant.troop)?;
        Ok(Vec::new())
    })
}
