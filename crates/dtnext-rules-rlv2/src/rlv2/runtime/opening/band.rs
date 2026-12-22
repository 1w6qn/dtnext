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
        let Some((position, offer)) = pending.find_kind("GAME_INIT_RELIC") else {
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

mod hooks;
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
    RunTxn::apply(state, |state| {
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
        let id = pick_band_grant(pkg, &theme, &item, now, &choice_key, pool.as_ref());
        let mut inventory = state
            .run_part("inventory")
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
            .run_part("troop")
            .unwrap_or_else(|| json!({"chars": {}}));
        if rules.training {
            training_effects::apply_band(state, pkg, &theme, &id, &mut troop)?;
        }
        let property = player.get("property").cloned().unwrap_or_else(|| json!({}));
        let module = state.run_part("module").unwrap_or_else(|| json!({}));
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
        state.save_part("player", grant.player)?;
        state.save_part("inventory", grant.inventory)?;
        state.save_part("module", grant.module)?;
        state.save_part("troop", grant.troop)?;
        Ok(Vec::new())
    })
}
