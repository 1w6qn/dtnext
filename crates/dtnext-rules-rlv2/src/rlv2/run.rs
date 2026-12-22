use dtnext_rules_core::prelude::*;
use super::exploration::{set_vision_value, vision_max, vision_value};
use super::*;
use super::buffs::{EffectQuery, OpeningEffect, Phase, Stack, View};
use super::runtime::{opening::BandPlan, pending::PendingQueue, profile::{AbortOpening, BandOrder, Topic}, Decision, RunTxn};


pub fn create_game(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::rlv2::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    runtime::opening::create(state, pkg, now, args, map_config, pool_config)
}

pub fn choose_initial_relic(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |draft| choose_initial_relic_inner(draft, pkg, now, select))
}

fn choose_initial_relic_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    let theme = common::require_playable_theme(state, pkg)?;
    let topic = Topic::parse(&theme).or_bad_request("当前主题没有可用的开局配方")?;
    let order = topic.profile().band_order;
    if order == BandOrder::GridOpening {
        return super::rogue_6_opening::choose_band(state, pkg, now, select);
    }
    let pool_config = active_pool_config(state, &theme)?;
    let mut player = common::require_player(state)?;
    let Some(BandPlan { pending, choice_key, item, count }) = BandPlan::select(&player, topic, select)? else {
        return Ok(Vec::new());
    };
    let granted_id = pick_band_grant(pkg, &theme, &item, now, &choice_key, pool_config.as_ref());

    let mut inventory = state.run_part("inventory")
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut relic_map = inventory.field_object("relic")
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relic_map.keys(), "r_", 0);
    relic_map.insert(
        index.clone(),
        json!({ "index": index, "id": granted_id, "count": count, "ts": now }),
    );
    if let Some(obj) = inventory.as_object_mut() {
        obj.insert("relic".into(), Value::Object(relic_map));
    }

    let mut troop = state.run_part("troop").unwrap_or_else(|| json!({"chars":{}}));
    if theme != super::rogue_4_mechanics::THEME {
        super::training_effects::apply_band(state, pkg, &theme, &granted_id, &mut troop)?;
    }

    let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let mut module = state.run_part("module")
        .unwrap_or_else(|| json!({}));
    let mut totem_draws = 0_i64;
    let effects = View::new(&theme).with_package(pkg).with_band(&granted_id).selected(Phase::Opening);
    let hp_id = format!("{theme}_hp");
    for effect in effects.opening() {
        match effect {
            OpeningEffect::SetDice { id } => {
                let mut dice = module.field_object("dice").cloned().unwrap_or_default();
                dice.insert("id".into(), json!(id));
                dice.entry("count".to_owned()).or_insert_with(|| json!(1));
                if let Some(obj) = module.as_object_mut() {
                    obj.insert("dice".into(), Value::Object(dice));
                }
            }
            OpeningEffect::LevelLimitUp { delta } => {
                let cur = property.field_i64("maxLevel").unwrap_or(10);
                if let Some(obj) = property.as_object_mut() {
                    obj.insert("maxLevel".into(), json!(cur + delta));
                }
            }
            OpeningEffect::ItemCover { id, count } if id == hp_id => {
                match topic {
                    Topic::Rogue1 => property["hp"] = json!({"current":count,"max":count}),
                    Topic::Rogue2 | Topic::Rogue3 => property["hp"]["current"] = json!(count),
                    _ => {}
                }
            }
            OpeningEffect::ImmediateReward { id, count } if topic != Topic::Rogue4 => {
                if topic == Topic::Rogue3 && id == "pool_all_totem" {
                    totem_draws = totem_draws.saturating_add(count);
                } else if topic == Topic::Rogue5 && id.ends_with("_stash_recruit_limit") {
                    if let Some(detail) = pkg.rogue_detail(&theme) {
                        super::training_effects::adjust_stash(&detail, &mut inventory, count)?;
                    }
                } else if id.ends_with("_vision") {
                    let max = if topic == Topic::Rogue3 {
                        Some(super::rogue_3_chaos::effective_vision_max(pkg, &inventory))
                    } else {
                        vision_max(pkg, &theme)
                    };
                    let value = vision_value(&module).saturating_add(count);
                    set_vision_value(&mut module, value, max);
                } else if topic == Topic::Rogue2 && id == "rogue_2_hpmax" {
                    for key in ["max", "current"] {
                        let before = property["hp"][key].i64_or_zero();
                        property["hp"][key] = json!(before.saturating_add(count));
                    }
                } else if topic == Topic::Rogue2 && id == super::rogue_2_combat::SURVIVOR_CONTRACT {
                    if let Some(current) = state.get(&["rlv2", "current"]) {
                        super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_GET", "RELIC", count);
                    }
                    let mut current = json!({"inventory":inventory});
                    add_inventory_relic(&mut current, id, now);
                    super::rogue_2_combat::update_battle_layers(pkg, &mut current, None);
                    inventory = current["inventory"].take();
                } else {
                    apply_resource_gain(&mut property, id, count);
                }
            }
            _ => {}
        }
    }
    if totem_draws > 0 {
        let game = state.run_part("game").unwrap_or_default();
        let mut current = json!({"game":game,"player":player,"inventory":inventory,"module":module});
        let extra_required = current["game"]["mode"] == "CHALLENGE"
            && current["game"]["predefined"].as_str().and_then(|id| {
                pkg.rogue_detail(&theme)?.dict_record("Challenges", id)
            }).is_some_and(|row| dtnext_data::record::strings(row.list("ChallengeConditionDes"))
                .any(|line| line.split('，').any(|clause| clause == "初始获得额外密文板")));
        let extra = if extra_required {
            View::for_run(pkg, &current).with_band(&granted_id).active(Phase::Opening)
                .amount(EffectQuery::new("rogue_3.extraOpeningTotems", "value", Stack::Sum)).filter(|n| *n > 0.0 && n.fract() == 0.0)
                .or_bad_request("该调查需要额外初始密文板，当前规则未提供数量")? as i64
        } else { 0 };
        for slot in 0..totem_draws.saturating_add(extra) {
            if let Some(id) = super::rogue_3_chaos::random_totem(&current, pkg, &format!("open-band-{slot}")) {
                super::battle_reward::gain_rogue_3_totem(state, pkg, &mut current, &id, now)?;
            }
        }
        player = current["player"].take();
        inventory = current["inventory"].take();
        module = current["module"].take();
    }
    if let Some(obj) = player.as_object_mut() {
        obj.insert("property".into(), property);
        pending.install(&mut player);
    }
    if theme == super::rogue_4_mechanics::THEME {
        let detail = pkg.rogue_detail(&theme).or_internal("缺少萨卡兹主题数据")?;
        let mut current = super::rogue_4_mechanics::current(state)?;
        current["inventory"] = inventory;
        current["module"] = module;
        current["troop"] = troop;
        let pushes = super::rogue_4_relics::on_gain(
            state, pkg, &detail, &mut current, &mut player, &granted_id, now,
        )?;
        current["player"] = player;
        super::rogue_4_mechanics::write_current(state, current)?;
        return Ok(pushes);
    }
    super::recruit_effects::freeze_rogue_2_tactical_upgrades(state, pkg, &granted_id)?;
    state.save_part("player", player)?;
    state.save_part("inventory", inventory)?;
    state.save_part("module", module)?;
    state.save_part("troop", troop)?;
    Ok(Vec::new())
}

/// select 是已下发 initExploreTool.items 的键，选取时不得重读内容或推进事件序号。
pub fn choose_initial_explore_tool(
    state: &mut PlayerState,
    now: i64,
    select: &str,
) -> RuleResult<bool> {
    RunTxn::decide(state, |candidate| {
        choose_explore_tool(candidate, now, select).map(|changed| {
            if changed { Decision::Commit(true) } else { Decision::Unchanged(false) }
        })
    })
}

fn choose_explore_tool(state: &mut PlayerState, now: i64, select: &str) -> RuleResult<bool> {
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = some_or!(current.get("player").cloned(), return Ok(false));
    let mut pending = PendingQueue::from_player(&player);
    let Some((position, offer)) = pending.find_kind("GAME_INIT_EXPLORE_TOOL") else {
        return Ok(false);
    };
    let Some((item_id, count)) = offer
        .get("content")
        .and_then(|content| content.get("initExploreTool"))
        .and_then(|event| event.get("items"))
        .and_then(Value::as_object)
        .and_then(|items| items.get(select))
        .and_then(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let count = item.field_i64("count").unwrap_or(1);
            Some((id, count))
        })
    else {
        return Ok(false);
    };
    pending.events_mut().remove(position);
    pending.install(&mut player);
    if current["game"]["theme"].as_str() != Some("rogue_3")
        || player["cursor"]["zone"].i64_or_zero() > 0
    {
        player["state"] = json!("WAIT_MOVE");
    }
    current["player"] = player.clone();
    if current["game"]["theme"] == "rogue_3" && current["game"]["mode"] == "CHALLENGE" {
        super::rogue_3_modes::gain_tool(state, &mut current, &item_id, count, now)?;
    } else {
        add_explore_tool(&mut current, &item_id, count, now);
    }
    state.save_part("player", player)?;
    state.save_present(&current, &["inventory"])?;
    Ok(true)
}

pub fn give_up_game(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    RunTxn::decide(state, |candidate| {
        let result = give_up(candidate, pkg, now)?;
        Ok(if matches!(result, GiveUpOutcome::Cleared) {
            Decision::Commit(result)
        } else {
            Decision::Unchanged(result)
        })
    })
}

fn give_up(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    let theme = some_or!(current_theme(state), return Ok(GiveUpOutcome::NoRun));
    // 请求可能在上一场战斗结算已入队后重发；不能把待领取的胜利改成放弃。
    if state
        .get(&["rlv2", "current", "player", "pending"])
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|events| {
            events.iter().any(|event| event.field_str("type") == Some("GAME_SETTLE"))
        })
    {
        return Ok(GiveUpOutcome::AlreadySettling);
    }
    let in_preparation =
        state.get_str(&["rlv2", "current", "player", "state"]).as_deref() == Some("INIT");
    if in_preparation {
        let abort = Topic::parse(&theme).map_or(AbortOpening::NeedsSettlement, |topic| topic.profile().abort_opening);
        match abort {
            AbortOpening::Clear => {
                crate::rlv2::settle::clear_current(state)?;
                return Ok(GiveUpOutcome::Cleared);
            }
            AbortOpening::RestoreLegacy => {
                super::rogue_6_opening::abort(state)?;
                return Ok(GiveUpOutcome::Cleared);
            }
            AbortOpening::NeedsSettlement => {}
        }
    }
    if in_preparation
        && state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("NORMAL")
    {
        // Native Init lists available starts, not whether this initiation may be
        // discarded without a settlement. Do not clear or settle the save by guessing.
        return Err(RuleError::bad_request("当前原包未标明该主题准备阶段的取消规则；可继续本次探索"));
    }
    let summary = crate::rlv2::settle::build_summary(state, pkg, now, 0)?;
    let event_index = next_event_index(state)?;
    let event = summary.event(state, event_index)?;
    state.set_value(&["rlv2", "current", "player", "pending"], json!([event]))?;
    state.set_value(&["rlv2", "current", "player", "state"], json!("PENDING"))?;
    summary.save_brief(state)?;
    Ok(GiveUpOutcome::Cleared)
}

/// 置顶保存在全局 rlv2.pinned，取消时须写 JSON null。
pub fn set_pinned(state: &mut PlayerState, pkg: &Package, id: Option<&str>) -> RuleResult<bool> {
    let target = match id {
        None | Some("") => Value::Null,
        Some(theme) => {
            if pkg.rogue_detail(theme).is_none() {
                return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
            }
            json!(theme)
        }
    };
    let before = state.get(&["rlv2", "pinned"]).unwrap_or(Value::Null);
    if before == target {
        return Ok(false);
    }
    state.set_value(&["rlv2", "pinned"], target)?;
    Ok(true)
}
