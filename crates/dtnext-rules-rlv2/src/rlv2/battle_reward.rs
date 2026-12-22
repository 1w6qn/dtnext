use super::runtime::{Decision, RunTxn, pending::PendingQueue};
use dtnext_rules_core::prelude::*;
use super::exploration::refresh_cursor_fog;
use super::*;

pub(super) fn gain_rogue_3_totem(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult {
    let totem = some_or!(current.pointer("/module/totem").filter(|totem| totem.is_object()), return Ok(()));
    let mut pieces = totem["totemPiece"].as_array().cloned().unwrap_or_default();
    let index = pieces.iter()
        .filter_map(|piece| piece["index"].as_str()?.strip_prefix("t_")?.parse::<usize>().ok())
        .max().unwrap_or(pieces.len()).saturating_add(1);
    let index = format!("t_{index}");
    let mut piece = json!({"id": id, "index": index, "used": false, "ts": now});
    super::rogue_3_progress::mark_collected(state, pkg, "totem", id, now)?;
    if let Some(affix) = super::rogue_3_chaos::totem_affix(current, pkg, &index) {
        super::rogue_3_progress::mark_collected(state, pkg, "affix", &affix, now)?;
        piece["affix"] = json!(affix);
    }
    pieces.push(piece);
    current["module"]["totem"]["totemPiece"] = Value::Array(pieces);
    run_counter_add(state, &["samiTotem"], 1);
    Ok(())
}

pub(super) fn recruit_ticket_variant(
    pkg: &Package,
    current: &Value,
    theme: &str,
    ticket_id: &str,
    source: &str,
) -> String {
    if theme == "rogue_5" {
        for buff in super::rogue_5_copper::active_buffs(pkg, current) {
            if buff.key == "change_reward" && buff.text("from").as_deref() == Some(ticket_id)
                && buff.text("mask").is_none_or(|mask| mask.split(',').any(|part| part.trim() == source))
            {
                if let Some(id) = buff.text("to") {
                    return id;
                }
            }
        }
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
    if theme == "rogue_6" {
        return Ok(());
    }
    let current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    let mut pool = super::recruit::battle_recruit_ticket_pool(detail, theme);
    if theme == super::rogue_4_mechanics::THEME {
        let current = super::rogue_4_mechanics::current(state)?;
        super::rogue_4_challenge::filter_tickets(&current, &mut pool);
    }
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
        let preferred = match super::rogue_2_modes::investigation(&current) {
            Some(11) => Some("rogue_2_recruit_ticket_special"),
            Some(12) => Some("rogue_2_recruit_ticket_support"),
            _ => None,
        };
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
        for item in items {
            if let Some(ticket_id) = item["id"].as_str() {
                item["id"] = json!(recruit_ticket_variant(
                    pkg, &current, theme, ticket_id, "battle",
                ));
            }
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
        let existing: Vec<_> = items
            .iter()
            .filter_map(|item| item["id"].as_str())
            .map(str::to_owned)
            .collect();
        let candidates: Vec<_> = pool
            .iter()
            .filter(|id| !existing.iter().any(|item| item == *id))
            .cloned()
            .collect();
        let additions = pick_pool_n(
            seed(
                now,
                theme,
                &format!("battle-recruit|{battle_id}|extra-options"),
            ),
            &candidates,
            extra_options,
            pool_config.as_ref(),
            PoolKind::RecruitTicket,
        );
        for id in additions {
            let id = recruit_ticket_variant(pkg, &current, theme, &id, "battle");
            if items
                .iter()
                .any(|item| item["id"].as_str() == Some(id.as_str()))
            {
                continue;
            }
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
    if theme == "rogue_1" && item["_actual_id"].as_str() == Some("1234") {
        let group = index.to_string();
        let path = ["rlv2", "run", "dramaRewards", &group];
        let actual = crate::ext::ext_get(state, &path)
            .filter(Value::is_string).or_bad_request("当前剧目奖励已失效")?;
        item["_actual_id"] = actual;
        crate::ext::ext_remove(state, &path)?;
    }
    let mission_before = (theme == "rogue_2").then(|| super::rogue_2_commission::resource(&player, &current)).flatten();
    let treasure = theme == "rogue_2" && item["id"].as_str() == Some("rogue_2_treasure");
    if treasure {
        use super::economy::{ResourceQuote, SpendKind, locked_chest_quote};
        let quote = match sub {
            0 => Some(locked_chest_quote(&detail, &theme)?),
            1 => Some(ResourceQuote::single(SpendKind::Reroll, 1)?),
            _ => None,
        };
        if let Some(quote) = quote {
            item["_actual_id"].as_str().filter(|id| !id.is_empty()).or_bad_request("当前漂流秘匣没有已生成的奖励")?;
            RuleError::reject_if(!quote.can_pay_parts(&player, &current), "开启漂流秘匣所需资源不足")?;
            // RunRewards charges the authored key once. Only the alternate
            // dice path consumes here before staging its continuation.
            if sub == 1 {
                quote.pay_parts(&mut player, &mut current)?;
            }
        }
    }
    if let Some(group) = pending.events_mut()[pos]
        .get_mut("content")
        .and_then(|c| c.get_mut("battleReward"))
        .and_then(|b| b.get_mut("rewards"))
        .and_then(Value::as_array_mut)
        .and_then(|rewards| rewards.get_mut(group_pos))
    {
        group["done"] = json!(1);
    }
    pending.install(&mut player);
    let pushes = if treasure && sub != 0 {
        Vec::new()
    } else {
        use super::economy::{ResourceQuote, TradePlan};
        let rewards = RunRewards::new(pkg, &theme, &detail, now);
        TradePlan::new(ResourceQuote::default(), vec![item.clone()])
            .commit(&rewards, state, &mut player, &mut current)?
    };
    if theme == "rogue_1" {
        super::rogue_1_endings::update_route(&current, &mut player);
    }
    if treasure && sub == 1 {
        super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
        super::rogue_2_combat::on_spend_dice(pkg, &mut current, 1);
        let seq = next_event_index(state)?;
        let content = dice_event_content(
            pkg, &theme, now, seq, &current, &detail, "rogue_2_dicegroup_9",
            false, 0, Vec::new(), pool_config.as_ref(),
        );
        crate::ext::ext_set(state, &["rlv2", "run", "treasure", &format!("e_{seq}")], item["_actual_id"].clone())?;
        let mut pending = PendingQueue::from_player(&player);
        let insert_at = pending.find_kind("BATTLE_REWARD").map_or(0, |(position, _)| position);
        pending.insert(insert_at, pending_event("DICE", seq, content));
        pending.install(&mut player);
        player["state"] = json!("PENDING");
        set_event_seq(state, seq + 1)?;
    }
    if theme == "rogue_2" {
        super::rogue_2_commission::resources(&mut player, &current, mission_before);
    }
    current["player"] = player;
    // 选到抗干扰指数等奖励后按当前 cursor 重算可见列（官方 1681 vision2→3 扩列）。
    refresh_cursor_fog(state, &mut current)?;
    scrap::removal_delta(state, &current)?;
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
    common::resolve_event(state, pkg, |state| finish_battle_reward_inner(state, pkg, now))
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
    if theme == "rogue_1" {
        crate::ext::ext_remove(state, &["rlv2", "run", "dramaRewards"])?;
    }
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

    if theme == "rogue_6" {
        map_changed |=
            super::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    current["player"] = player.clone();
    state.save_part("player", player)?;
    if map_changed {
        scrap::removal_delta(state, &current)?;
        state.save_part("map", &current["map"])?;
        if theme == "rogue_6" {
            state.save_part("module", &current["module"])?;
        }
    }
    if matches!(theme.as_str(), "rogue_5" | super::rogue_4_mechanics::THEME) {
        for (section, before) in [("module", module_before), ("inventory", inventory_before)] {
            if current.get(section) != before.as_ref() {
                state.save_part(section, &current[section])?;
            }
        }
        if theme == super::rogue_4_mechanics::THEME && current.get("troop") != troop_before.as_ref() {
            state.save_part("troop", &current["troop"])?;
        }
    }
    // 官方 1687/1701：清事件后按 visited ∪ [cursor_x, cursor_x+vision-1] 重算迷雾，
    // 可见的战斗节点补齐预分配关卡（第二场战斗可直接开）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, &mut refreshed)?;
        if map_changed || refreshed.get("map") != current.get("map") {
            state.save_part("map", &refreshed["map"])?;
        }
    }
    Ok(pushes)
}
