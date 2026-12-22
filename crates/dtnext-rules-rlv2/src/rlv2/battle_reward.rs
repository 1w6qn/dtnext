use super::runtime::{Decision, RunTxn, pending::PendingQueue};
use dtnext_rules_core::prelude::*;
use super::exploration::refresh_cursor_fog;
use super::*;

pub(super) use super::battle::policy::claim::gain_rogue_3_totem;
use super::battle::policy::{BattleRules, claim::{ClaimAction, ClaimPhase}};

pub(super) fn recruit_ticket_variant(
    pkg: &Package,
    current: &Value,
    theme: &str,
    ticket_id: &str,
    source: &str,
) -> String {
    if let Some(id) = BattleRules::for_theme(theme).claim.ticket_override(pkg, current, ticket_id, source) {
        return id;
    }
    for (_, buffs) in active_relic_buffs(pkg, current, theme) {
        if let Some(variant) = buffs.into_iter().find_map(|buff| {
            if buff.key != "change_reward" || buff.text("from").as_deref() != Some(ticket_id) {
                return None;
            }
            let mask = buff.text("mask").unwrap_or_default();
            if !mask.is_empty() && !mask.split(',').map(str::trim).any(|entry| entry == source) {
                return None;
            }
            buff.text("to")
        }) {
            return variant;
        }
    }
    ticket_id.to_owned()
}

pub(super) fn append_recruit_ticket_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    now: i64,
    battle_id: &str,
    rewards: &mut Vec<Value>,
) -> RuleResult {
    let hooks = BattleRules::for_theme(theme).claim;
    if !hooks.awards_recruit_tickets() { return Ok(()); }
    let current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    let mut pool = super::recruit::battle_recruit_ticket_pool(detail, theme);
    hooks.filter_tickets(state, &mut pool)?;
    if pool.is_empty() {
        return Ok(());
    }
    let pool_config = super::active_pool_config(state, theme)?;
    let ticket_group = rewards.iter().position(|group| {
        group["items"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&format!("{theme}_recruit_ticket_")))
            })
        })
    });
    let ticket_group = match ticket_group {
        Some(index) => index,
        None => {
            let Some(ticket) = pick_pool_n(
                seed(now, theme, &format!("battle-recruit|{battle_id}|base")),
                &pool,
                1,
                pool_config.as_ref(),
                PoolKind::RecruitTicket,
            )
            .pop() else {
                return Ok(());
            };
            let index = rewards.len();
            rewards.push(json!({
                "index": index,
                "items": [{"sub":0,"id":ticket,"count":1}],
                "done": 0,
            }));
            index
        }
    };
    if let Some(items) = rewards
        .get_mut(ticket_group)
        .and_then(|group| group.get_mut("items"))
        .and_then(Value::as_array_mut)
    {
        let preferred = hooks.special_ticket(&current);
        if let Some(ticket) = preferred.filter(|id| {
            pool.iter().any(|item| item.as_str() == *id)
                && pool_config.as_ref().and_then(|config| config.weight(PoolKind::RecruitTicket, id)) != Some(0)
                && !items.iter().any(|item| item["id"].as_str() == Some(*id))
        }) {
            // 未知实际提高倍率，用战斗种子在一半胜场追加指定职业候选。
            let mut rng = SeededRng::new(seed(now, theme, &format!("investigation-ticket|{battle_id}")));
            if rng_chance(&mut rng, 0.5) {
                let sub = items.len();
                items.push(json!({"sub":sub,"id":ticket,"count":1}));
            }
        }
        let mut displayed = std::collections::BTreeSet::new();
        items.retain_mut(|item| {
            let Some(ticket_id) = item.field_str("id") else { return true; };
            let id = recruit_ticket_variant(pkg, &current, theme, ticket_id, "battle");
            if !displayed.insert(id.clone()) { return false; }
            item["id"] = json!(id);
            true
        });
        for (sub, item) in items.iter_mut().enumerate() {
            item["sub"] = json!(sub);
        }
    }
    let mut extra_options = 0usize;
    let mut extra_tickets = 0usize;
    for (slot, buffs) in active_relic_buffs(pkg, &current, theme) {
        for (index, buff) in buffs.iter().enumerate() {
            match buff.key.as_str() {
                "battle_extra_recruit_ticket" => {
                    extra_options = extra_options.saturating_add(
                        buff.num("count")
                            .filter(|count| count.is_finite() && *count > 0.0)
                            .map(|count| count as usize)
                            .unwrap_or(0)
                            .min(8),
                    );
                }
                "battle_extra_recruit" => {
                    let probability = buff.num("up").unwrap_or(0.0).clamp(0.0, 1.0);
                    let mut buff_rng = SeededRng::new(seed(
                        now,
                        theme,
                        &format!("battle-extra-recruit|{battle_id}|{slot}|{index}"),
                    ));
                    if rng_chance(&mut buff_rng, probability) {
                        extra_tickets = extra_tickets.saturating_add(1);
                    }
                }
                _ => {}
            }
        }
    }
    if extra_options > 0 {
        let Some(items) = rewards
            .get_mut(ticket_group)
            .and_then(|group| group.get_mut("items"))
            .and_then(Value::as_array_mut)
        else {
            return Ok(());
        };
        let rng_seed = seed(now, theme, &format!("battle-recruit|{battle_id}|extra-options"));
        let existed: std::collections::BTreeSet<_> = items.iter().filter_map(|item| item.field_str("id")).collect();
        let mut by_id = std::collections::BTreeMap::<String, usize>::new();
        let mut candidates = Vec::<(String, usize)>::new();
        let mut weighted = false;
        for raw in &pool {
            let id = recruit_ticket_variant(pkg, &current, theme, raw, "battle");
            if existed.contains(id.as_str()) { continue; }
            let hint = pool_config.as_ref().and_then(|config| config.weight(PoolKind::RecruitTicket, raw));
            weighted |= hint.is_some();
            let weight = usize::from(hint.unwrap_or(1));
            if weight == 0 { continue; }
            if let Some(&index) = by_id.get(&id) {
                weighted = true;
                candidates[index].1 = candidates[index].1.saturating_add(weight);
            } else {
                by_id.insert(id.clone(), candidates.len());
                candidates.push((id, weight));
            }
        }
        let additions = if !weighted {
            let ids: Vec<_> = candidates.into_iter().map(|(id, _)| id).collect();
            pick_pool_n(rng_seed, &ids, extra_options, None, PoolKind::RecruitTicket)
        } else {
            let mut rng = SeededRng::new(rng_seed);
            let mut remaining: Vec<_> = (0..candidates.len()).collect();
            let mut picked = Vec::new();
            for _ in 0..extra_options.min(remaining.len()) {
                let total = remaining.iter().map(|&index| candidates[index].1).sum();
                let mut draw = rng_below(&mut rng, total);
                let position = remaining.iter().position(|&index| {
                    let weight = candidates[index].1;
                    if draw < weight { true } else { draw -= weight; false }
                }).expect("positive recruit option weights");
                picked.push(remaining.remove(position));
            }
            picked.sort_unstable();
            picked.into_iter().map(|index| candidates[index].0.clone()).collect()
        };
        for id in additions {
            let sub = items.len();
            items.push(json!({"sub":sub,"id":id,"count":1}));
        }
    }
    for extra in 0..extra_tickets {
        let Some(ticket) = pick_pool_n(
            seed(
                now,
                theme,
                &format!("battle-extra-ticket|{battle_id}|{extra}"),
            ),
            &pool,
            1,
            pool_config.as_ref(),
            PoolKind::RecruitTicket,
        )
        .pop() else {
            break;
        };
        let ticket = recruit_ticket_variant(pkg, &current, theme, &ticket, "battle");
        let index = rewards.len();
        rewards.push(json!({
            "index": index,
            "items": [{"sub":0,"id":ticket,"count":1}],
            "done": 0,
        }));
    }
    Ok(())
}

/// An authored independent ticket drop (not an extra option on the normal
/// ticket group). Its own source is part of the seed and cannot reapply radio.
pub(super) fn append_independent_recruit_ticket_drop(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
    theme: &str, now: i64, battle_id: &str, source: &str, rewards: &mut Vec<Value>,
) -> RuleResult {
    let hooks = BattleRules::for_theme(theme).claim;
    if !hooks.awards_recruit_tickets() { return Ok(()); }
    let mut pool = super::recruit::battle_recruit_ticket_pool(detail, theme);
    hooks.filter_tickets(state, &mut pool)?;
    let config = active_pool_config(state, theme)?;
    if let Some(ticket) = pick_pool_n(seed(now, theme, &format!("battle-recruit|{battle_id}|{source}")),
        &pool, 1, config.as_ref(), PoolKind::RecruitTicket).pop()
    {
        let id = recruit_ticket_variant(pkg, current, theme, &ticket, "battle");
        rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"sub":0,"count":1}]}));
    }
    Ok(())
}

pub(super) use super::economy::RunRewards;

pub fn choose_battle_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    index: i64,
    sub: i64,
) -> RuleResult<(bool, Vec<Value>)> {
    RunTxn::decide(state, |candidate| {
        let (changed, pushes) = choose_battle_reward_inner(candidate, pkg, now, index, sub)?;
        Ok(if changed { Decision::Commit((true, pushes)) } else { Decision::Unchanged((false, pushes)) })
    })
}

fn choose_battle_reward_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    index: i64,
    sub: i64,
) -> RuleResult<(bool, Vec<Value>)> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let mut pending = PendingQueue::from_player(&player);
    let Some((pos, reward)) = pending.find_kind("BATTLE_REWARD") else {
        return Ok((false, Vec::new()));
    };
    RuleError::reject_if(pos != 0, "请先处理前序事件")?;
    let Some(rewards) = reward
        .get("content")
        .and_then(|c| c.get("battleReward"))
        .and_then(|b| b.get("rewards"))
        .and_then(Value::as_array)
    else {
        return Ok((false, Vec::new()));
    };
    let Some(group_pos) = rewards
        .iter()
        .position(|group| group.field_i64("index") == Some(index))
    else {
        return Ok((false, Vec::new()));
    };
    let group = &rewards[group_pos];
    if group.field_i64("done").unwrap_or(0) != 0 {
        return Ok((false, Vec::new()));
    }
    let items = some_or!(group.field_array("items"), return Ok((false, Vec::new())));
    let Some(mut item) = items
        .iter()
        .find(|item| item.field_i64("sub") == Some(sub))
        .cloned()
    else {
        return Ok((false, Vec::new()));
    };
    let hooks = BattleRules::for_theme(&theme).claim;
    let pushes = {
        let mut phase = ClaimPhase {
            state, pkg, player: &mut player, current: &mut current, theme: &theme, detail: &detail,
            pool: pool_config.as_ref(), now, index, sub,
        };
        let plan = hooks.preflight(&mut phase, &mut item)?;
        if let Some(group) = pending.events_mut()[pos]
            .get_mut("content")
            .and_then(|c| c.get_mut("battleReward"))
            .and_then(|b| b.get_mut("rewards"))
            .and_then(Value::as_array_mut)
            .and_then(|rewards| rewards.get_mut(group_pos))
        {
            group["done"] = json!(1);
        }
        pending.install(phase.player);
        let pushes = if plan.action == ClaimAction::Grant {
            use super::economy::{ResourceQuote, TradePlan};
            let rewards = RunRewards::new(pkg, &theme, &detail, now).from_posted_battle();
            TradePlan::new(ResourceQuote::default(), vec![item.clone()])
                .commit(&rewards, phase.state, phase.player, phase.current)?
        } else {
            Vec::new()
        };
        hooks.granted(&mut phase, &item, plan)?;
        pushes
    };
    current["player"] = player;
    // 选到抗干扰指数等奖励后按当前 cursor 重算可见列（官方 1681 vision2→3 扩列）。
    refresh_cursor_fog(state, pkg, &mut current)?;
    hooks.before_map_update(state, &current)?;
    state.set_value(&["rlv2", "current"], current)?;
    common::refresh_missions(state, pkg)?;
    Ok((true, pushes))
}

/// 官服抓包中，层末领奖后可能直接进入 DICE 或 PREDICT。
pub fn finish_battle_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    common::resolve_event(state, pkg, now, |state| finish_battle_reward_inner(state, pkg, now))
}

fn finish_battle_reward_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut current = common::require_current(state)?;
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let mut pending = PendingQueue::from_player(&player);
    let (pos, reward) = pending.find_kind("BATTLE_REWARD").or_bad_request("当前没有待领取的战斗奖励")?;
    RuleError::reject_if(pos != 0, "当前还有未完成的奖励事件")?;
    let event_index = reward.field_str("index").unwrap_or_default().to_string();
    pending.events_mut().remove(pos);
    let hooks = BattleRules::for_theme(&theme).claim;
    hooks.close_markers(state)?;
    let still_pending = !pending.is_empty();
    pending.install(&mut player);
    player["state"] = json!(if still_pending {
        "PENDING"
    } else {
        "WAIT_MOVE"
    });

    let module_before = current.get("module").cloned();
    let inventory_before = current.get("inventory").cloned();
    let troop_before = current.get("troop").cloned();
    let mut map_changed = false;
    let mut pushes = Vec::new();
    if !still_pending {
        map_changed = advance_after_node_leave(
            state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
        )?.apply_transition(&mut player, &mut pushes);
    }

    map_changed |= hooks.post_transition(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    current["player"] = player.clone();
    state.save_part("player", player)?;
    if map_changed {
        hooks.before_map_update(state, &current)?;
        state.save_part("map", &current["map"])?;
        if hooks.persists_module_with_map() {
            state.save_part("module", &current["module"])?;
        }
    }
    let parts = hooks.persist_changed_parts();
    for (section, before) in [("module", module_before), ("inventory", inventory_before), ("troop", troop_before)] {
        if parts.contains(&section) && current.get(section) != before.as_ref() {
            state.save_part(section, &current[section])?;
        }
    }
    // 官方 1687/1701：清事件后按 visited ∪ [cursor_x, cursor_x+vision-1] 重算迷雾，
    // 可见的战斗节点补齐预分配关卡（第二场战斗可直接开）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, pkg, &mut refreshed)?;
        if map_changed || refreshed.get("map") != current.get("map") {
            state.save_part("map", &refreshed["map"])?;
        }
    }
    Ok(pushes)
}
