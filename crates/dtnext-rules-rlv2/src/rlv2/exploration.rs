use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::*;

/// 开局前置事件可单独消费，处理后仍处于 INIT。实际进层时才生成地图与游标。
pub fn finish_event(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult<Vec<Value>> {
    state.try_update(|candidate| finish_event_inner(candidate, pkg, now))
}

fn finish_event_inner(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult<Vec<Value>> {
    let theme = common::require_playable_theme(state, pkg)?;
    if theme == "rogue_6" {
        return super::rogue_6_opening::finish_event(state, pkg, now);
    }
    if theme == "rogue_1" && super::rogue_1_opening::finish_initial_event(state, pkg, now)? {
        return Ok(Vec::new());
    }
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    RuleError::reject_if(player["state"] != "INIT", "集成战略对局已进入地图")?;
    let pending = player["pending"].as_array_mut().or_internal("开局事件队列缺失")?;
    let first = pending.first().and_then(|event| event["type"].as_str());
    let special = matches!(current["game"]["mode"].as_str(), Some("CHALLENGE" | "MONTH_TEAM"));
    if matches!(first, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
        match theme.as_str() {
            "rogue_2" | "rogue_5" if special => {
                let event = pending.remove(0);
                return super::opening::finish_mapped_opening(
                    state, pkg, now, &theme, current, player, event,
                );
            }
            "rogue_3" => {
                let event = pending.remove(0);
                current["player"] = player;
                return super::rogue_3_modes::finish_opening(state, pkg, now, current, event);
            }
            super::rogue_4_mechanics::THEME => {
                if first == Some("GAME_INIT_TEAM") {
                    super::rogue_4_mechanics::finish_narrator(state, pkg, current)?;
                } else {
                    super::rogue_4_progress::finish_initial_holdings(state, pkg, now, current)?;
                }
                return Ok(Vec::new());
            }
            _ => {}
        }
    }
    match theme.as_str() {
        "rogue_2" | "rogue_5" | super::rogue_4_mechanics::THEME => {
            super::recruit::require_initial_tickets(pending, &current)?;
        }
        "rogue_3" if !super::recruit::initial_tickets_processed(pending, &current) => {
            return Err(RuleError::bad_request("请先完成萨米初始招募与装备选择"));
        }
        _ => {}
    }
    if first == Some("GAME_INIT_MODE_RELIC") {
        pending.remove(0);
        state.save_part("player", player)?;
        return Ok(Vec::new());
    }
    let consumed = pending.len() as i64;
    let event_seq = crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]).unwrap_or(consumed);
    let mode_grade = current["game"]["modeGrade"].i64_or_zero();
    let map_seed = seed(now, &theme, &mode_grade.to_string());
    let retained = saved_floor_cursor(&current, &player, 1, false)?;
    if let Some(cursor) = retained.as_ref().filter(|cursor| cursor["position"].is_object()) {
        player["cursor"] = cursor.clone();
        player["pending"] = json!([]);
        player["state"] = json!("WAIT_MOVE");
        state.save_part("player", player)?;
        return Ok(Vec::new());
    }
    let mut map = current.get("map").cloned().unwrap_or_else(|| json!({}));
    let truth = if retained.is_some() {
        None
    } else {
        let (generated, truth) = generate_run_zone(state, pkg, &theme, 1, map_seed)?;
        merge_generated_zones(&mut map, &generated);
        truth
    };
    // 迷雾主题：难度 >=12 进层先 -1，再按新 vision 揭示入口列（官方 1671 grade15→vision2 仅 x0）。
    let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
    if theme == super::rogue_4_mechanics::THEME {
        if retained.is_none() {
            super::rogue_4_story::configure_floor(state, pkg, &current, 1, &mut map);
            super::rogue_4_challenge::configure_floor(pkg, &current, 1, &mut map["zones"]["1"], map_seed);
            super::rogue_4_refresh::project(state, pkg, &current, &mut map["zones"]["1"]);
        }
        super::rogue_4_mechanics::on_floor(state, pkg, &mut current, &mut player, 1, now)?;
        module = current["module"].take();
        state.save_part("inventory", current["inventory"].take())?;
    } else if theme == "rogue_2" {
        super::rogue_2_progress::note_zone(state, &current, 1)?;
        super::rogue_2_difficulty::grant_floor_dice(pkg, &current, &mut module);
    } else if theme == "rogue_3" {
        current["player"] = player;
        super::rogue_3_chaos::enter_zone(&mut current, pkg, 1);
        super::rogue_3_progress::enter_zone(state, pkg, &mut current, 1);
        super::rogue_3_chaos::record_changes(state, pkg, &current, now)?;
        player = current["player"].take();
        module = current["module"].take();
    }
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", "1"], truth)?;
        if theme != "rogue_1" {
            reveal_entry_layer(state, "1", &mut map, vision_value(&module))?;
        }
    }
    let (next_state, next_pending, next_seq) = if theme == "rogue_3" {
        (
            "PENDING",
            vec![json!({
                "index": format!("e_{event_seq}"),
                "type": "PREDICT",
                "content": { "predict": {} }
            })],
            event_seq + 1,
        )
    } else {
        ("WAIT_MOVE", Vec::new(), event_seq)
    };
    player["state"] = json!(next_state);
    player["cursor"] = json!({"zone":1,"position":null});
    super::rogue_2_modes::progress(pkg, &current, &mut player, "ZONE_ENTER", "", 1);
    if retained.is_none() {
        player["trace"] = json!([]);
    }
    player["pending"] = Value::Array(next_pending);
    if theme == "rogue_1" {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "exploring"], 1)?;
        crate::ext::ext_set_i64(state, &["rlv2", "run", "items"], 0)?;
        super::rogue_1_opening::refresh_mission(state, pkg, &mut player);
    }
    state.save_part("player", player)?;
    if theme == "rogue_2" && special {
        super::rogue_2_modes::record_month_floor(state, &current, pkg, 1)?;
    }
    state.save_part("map", map)?;
    state.save_part("module", module)?;
    set_event_seq(state, next_seq)?;
    super::rogue_4_challenge::update(state, pkg)?;
    if theme == "rogue_5" {
        let detail = pkg.rogue_detail(&theme).or_internal("界园内容包缺失")?;
        let mut current = common::require_current(state)?;
        run_counter_add(state, &["enteredZones", "zone_1"], 1);
        super::rogue_5_progress::record_month_floor(state, pkg, &current, 1)?;
        let event = super::rogue_5_copper::enter_floor(state, pkg, &mut current, now, 1)?;
        current["player"]["pending"] = json!([event]);
        current["player"]["state"] = json!("PENDING");
        state.save_part("player", current["player"].take())?;
        state.save_part("module", current["module"].take())?;
        super::recruit::reward_stashed_recruit_on_floor(
            state,
            pkg,
            &detail,
            &mut current,
            1,
            now,
        )?;
        state.save_part("inventory", current["inventory"].take())?;
    }
    super::rogue_3_modes::refresh_investigation_tasks(state, pkg)?;
    Ok(Vec::new())
}

/// 官服的预测确认响应包含未变化的 record 和 map，只需修改 player。
pub fn confirm_predict(state: &mut PlayerState) -> RuleResult {
    let mut player = common::require_player(state)?;
    common::ensure_active(&player)?;
    let mut pending = common::pending_events(&player);
    RuleError::reject_if(pending.first().and_then(|event| event["type"].as_str()) != Some("PREDICT"), "当前没有待确认的预测")?;
    pending.remove(0);
    player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
    player["pending"] = Value::Array(pending);
    state.save_part("player", player)?;
    Ok(())
}

/// 官服确认结局变化时保留 pending、cursor 和 trace。
pub fn read_ending_change(state: &mut PlayerState) -> RuleResult<bool> {
    let mut player = common::require_player(state)?;
    common::ensure_active(&player)?;
    if player["chgEnding"].as_bool() != Some(true) {
        return Ok(false);
    }
    player["chgEnding"] = json!(false);
    if matches!(player["state"].as_str(), Some("WAIT_MOVE" | "PENDING")) {
        let ready = if player["pending"].as_array().is_some_and(|entries| !entries.is_empty()) {
            "PENDING"
        } else {
            "WAIT_MOVE"
        };
        player["state"] = json!(ready);
    }
    state.save_part("player", player)?;
    Ok(true)
}

/// zoneReward 是已入包奖励的展示队列，确认时不能重复发奖。
pub fn confirm_zone_reward(state: &mut PlayerState, item_type: &str) -> RuleResult<bool> {
    RuleError::reject_if(item_type.is_empty(), "区域奖励类型不能为空")?;
    common::ensure_active(&common::require_player(state)?)?;
    state.remove_value_with_delta(&["rlv2", "current", "player", "zoneReward", item_type])
        .map_err(Into::into)
}

fn reroll_stage(detail: &Record<'_>, zone: i64, ty: i64, rng: &mut SeededRng) -> Option<String> {
    let prefix = match ty {
        EV_BATTLE_SHOP => return map::shop_stage(detail, "rogue_4", zone),
        1 => format!("ro4_n_{zone}_"),
        2 => format!("ro4_e_{zone}_"),
        _ => return None,
    };
    let mut pool = Vec::new();
    let stages = detail.list("Stages")?;
    for i in 0..stages.len() {
        let stage = some_or!(stages.table(i).and_then(|row| row.str("Key")), continue);
        if stage.starts_with(&prefix) {
            pool.push(stage.to_string());
        }
    }
    if pool.is_empty() {
        None
    } else {
        Some(pool[rng_below(rng, pool.len())].clone())
    }
}

pub fn reroll_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    node_index: &str,
) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    if theme == "rogue_5" && !node_index.is_empty() {
        return super::rogue_5_copper::reroll_node(state, pkg, node_index);
    }
    if theme != "rogue_4" || node_index.is_empty() {
        return Ok(false);
    }
    let detail = some_or!(pkg.rogue_detail(&theme), return Ok(false));
    let current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let player = some_or!(current.get("player"), return Ok(false));
    if player.field_str("state") != Some("WAIT_MOVE")
        || player.field_array("pending")
            .is_some_and(|pending| !pending.is_empty())
    {
        return Ok(false);
    }
    let zone = some_or!(player["cursor"]["zone"].as_i64(), return Ok(false));
    let zones = some_or!(current["map"]["zones"].as_object(), return Ok(false));
    let Some((zone_key, map_zone)) = zones.iter().find(|(key, value)| {
        key.as_str() == zone.to_string() || value.field_i64("index") == Some(zone)
    }) else {
        return Ok(false);
    };
    let zone_id = some_or!(map_zone.field_str("id"), return Ok(false));
    let Some(mut node) = map_zone.pointer(&format!("/nodes/{node_index}")).cloned() else {
        return Ok(false);
    };
    let current_type = some_or!(node.field_i64("type"), return Ok(false));
    if matches!(current_type, 4 | 8_192 | 32_768 | 65_536 | 131_072) || node["fts"].is_i64() {
        return Ok(false);
    }
    let refresh = some_or!(node.field_object("refresh"), return Ok(false));
    let used_count = refresh.field_i64("usedCount")
        .unwrap_or(0)
        .max(0);
    let base = i64::from(super::rogue_4_challenge::id(&current) != Some(5));
    let max_count = base + super::rogue_4_mechanics::buff_amount(pkg, &current, "add_node_refresh_count", "count");
    if used_count >= max_count {
        return Ok(false);
    }
    let shop = (current_type != EV_BATTLE_SHOP)
        .then(|| super::rogue_4_refresh::forced_shop(state, pkg, &current, zone_id)).flatten();
    let cost = shop.unwrap_or_else(|| super::rogue_4_refresh::cost(pkg, &current, used_count));
    let cost_item_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("RefreshNodeItemId"))
        .unwrap_or_default()
        .to_string();
    if cost > 0 && cost_item_id.is_empty() {
        return Ok(false);
    }

    let mut fragment_slots = Vec::new();
    let mut consumable_debit = 0i64;
    if cost > 0 {
        let fragments = current["module"]["fragment"]["fragments"].as_object();
        let mut slots: Vec<String> = fragments
            .map(|map| {
                map.iter()
                    .filter(|(_, row)| {
                        row.field_str("id") == Some(cost_item_id.as_str())
                            && row.field_bool("used") != Some(true)
                    })
                    .map(|(slot, _)| slot.clone())
                    .collect()
            })
            .unwrap_or_default();
        slots.sort();
        fragment_slots.extend(slots.into_iter().take(cost as usize));
        let remain = cost.saturating_sub(fragment_slots.len() as i64);
        if remain > 0 {
            let have = current
                .pointer(&format!("/inventory/consumable/{cost_item_id}"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if have < remain {
                return Ok(false);
            }
            consumable_debit = remain;
        }
    }

    let mut rng = SeededRng::new(seed(
        now,
        &theme,
        &format!("reroll-node|{zone_id}|{node_index}|{used_count}"),
    ));
    let Some(mut next_type) = shop.map(|_| EV_BATTLE_SHOP)
        .or_else(|| super::rogue_4_story::forced_reroll(&current, zone_id))
        .or_else(|| super::rogue_4_refresh::pick(state, pkg, &detail, &current, zone_id, current_type, &mut rng))
    else {
        return Ok(false);
    };
    let floor = super::rogue_4_story::stage_pool_floor(&current, zone);
    let mut next_stage = reroll_stage(&detail, floor, next_type, &mut rng);
    if matches!(next_type, 1 | 2) && next_stage.is_none() && current_type != 1 {
        next_type = 1;
        next_stage = reroll_stage(&detail, floor, next_type, &mut rng);
    }
    if matches!(next_type, 1 | 2) && next_stage.is_none() {
        return Ok(false);
    }
    if let Some(object) = node.as_object_mut() {
        object.insert("type".into(), json!(next_type));
        if let Some(stage) = next_stage {
            object.insert("stage".into(), json!(stage));
        } else {
            if object.remove("stage").is_some() {
                state.remove_value_with_delta(&[
                    "rlv2", "current", "map", "zones", zone_key, "nodes", node_index, "stage",
                ])?;
            }
        }
        let refresh = object
            .entry("refresh".to_string())
            .or_insert_with(|| json!({}));
        if let Some(refresh) = refresh.as_object_mut() {
            refresh.insert("usedCount".into(), json!(used_count + 1));
            refresh.insert("count".into(), json!(max_count));
            refresh.insert("cost".into(), json!(super::rogue_4_refresh::cost(pkg, &current, used_count + 1)));
        }
    }

    state.set_value(
        &[
            "rlv2", "current", "map", "zones", zone_key, "nodes", node_index,
        ],
        node,
    )?;
    for slot in &fragment_slots {
        state.set_value(
            &[
                "rlv2",
                "current",
                "module",
                "fragment",
                "fragments",
                slot,
                "used",
            ],
            json!(true),
        )?;
    }
    if consumable_debit > 0 {
        let path = [
            "rlv2",
            "current",
            "inventory",
            "consumable",
            cost_item_id.as_str(),
        ];
        let have = state.get_i64_or_zero(&path);
        state.set_i64(&path, (have - consumable_debit).max(0))?;
    }
    let mut current = super::rogue_4_mechanics::current(state)?;
    if shop.is_some() {
        super::rogue_4_refresh::mark_shop_used(state, zone_id)?;
    }
    if shop.is_some() || (next_type == EV_REST && super::rogue_4_upgrade::unlocked(&current, "REST", "node_update_5")) {
        super::rogue_4_refresh::refresh_projection(state, pkg, &mut current);
        state.save_part("map", current["map"].take())?;
    }
    state.set_i64(&["rlv2", "current", "module", "fragment", "totalWeight"], super::rogue_4_mechanics::total_weight(&current))?;
    Ok(true)
}

/// 战斗节点走 moveAndBattleStart，普通移动不能触发战斗。
pub fn move_to(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, to: &Value) -> RuleResult {
    match current_theme(state).as_deref() {
        Some("rogue_6") => Err(RuleError::bad_request("黑流树海必须使用网格移动")),
        Some("rogue_2" | "rogue_3" | "rogue_5" | super::rogue_4_mechanics::THEME) => {
            state.try_update(|candidate| {
                move_to_event(candidate, pkg, now, to)?;
                super::rogue_3_modes::refresh_investigation_tasks(candidate, pkg)?;
                Ok(())
            })
        }
        _ => move_to_event(state, pkg, now, to),
    }
}

pub(super) fn shop_closed(state: &mut PlayerState, theme: &str, node_type: i64) -> bool {
    matches!(node_type, EV_BATTLE_SHOP | EV_SHOP)
        && map::shop_stages(theme).is_some_and(|stages| stages.into_iter().any(|stage| {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "wonStages", stage]).unwrap_or(0) > 0
        }))
}

pub(super) fn move_to_event(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
) -> RuleResult {
    let theme = common::require_playable_theme(state, pkg)?;
    let pool_config = active_pool_config(state, &theme)?;
    let mut current = common::require_current(state)?;
    {
        let player = current.get("player").or_bad_request("当前没有进行中的集成战略对局")?;
        RuleError::reject_if(player.field_str("state") != Some("WAIT_MOVE"), "当前不处于可移动状态")?;
        let busy = player.field_array("pending").is_some_and(|pending| !pending.is_empty());
        RuleError::reject_if(busy, "当前还有未处理的事件")?;
    }
    let (zone, from) = {
        let cursor = current
            .get("player")
            .and_then(|player| player.get("cursor")).or_bad_request("当前不在地图层")?;
        let zone = cursor.field_i64("zone").unwrap_or(0);
        RuleError::reject_if(zone <= 0, "当前不在地图层")?;
        (zone, cursor.get("position").cloned().unwrap_or(Value::Null))
    };
    let (Some(x), Some(y)) = (
        to.field_i64("x"),
        to.field_i64("y"),
    ) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let detail = common::theme_detail(pkg, &theme)?;
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes")).and_then(Value::as_object).or_bad_request("当前层地图不存在")?;
    // 新层入口列：题目生成的层起点列（抓包主题恒为 x=0；rogue_6 固定模板起点在非 0 列）。
    let entry_x = nodes
        .iter()
        .filter_map(|(_, node)| {
            node.get("pos")
                .and_then(|pos| pos.get("x"))
                .and_then(Value::as_i64)
        })
        .min()
        .unwrap_or(0);
    let is_portal_zone = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("zone_s_"));
    let node_index = nodes
        .iter()
        .find(|(_, node)| node_position_is(node, x, y))
        .map(|(index, _)| index.clone()).or_bad_request("目标节点不存在")?;
    let target = nodes.get(&node_index).cloned().or_bad_request("目标节点不存在")?;
    // 迷雾节点以服务端私有 shadow 的真实类型判定（公开 type=256 无信息量）。
    let truth = truth_node(state, &zone_key, &node_index);
    let public_type = target.field_i64("type").unwrap_or(0);
    let node_type = truth.as_ref().map(|(ty, _)| *ty).unwrap_or(public_type);
    let hidden_battle = target.field_i64("visibility") == Some(HIDE_BATTLE);
    if node_type & 0b111 != 0 || public_type & 0b111 != 0
        || (hidden_battle && !is_portal_zone && !(theme == "rogue_6" && node_type == 262_144))
    {
        return Err(RuleError::bad_request(
            "目标节点需要开战，请使用 /rlv2/moveAndBattleStart",
        ));
    }
    let portal_entry = if is_portal_zone && from.is_null() && x > entry_x {
        nodes
            .iter()
            .find(|(_, node)| node_position_is(node, entry_x, 0))
            .map(|(index, node)| {
                (
                    index.clone(),
                    node.get("pos").cloned().unwrap_or(Value::Null),
                )
            })
    } else {
        None
    };
    // portal 子图可从入口节点直接选后续列；官服 trace 同时记录自动经过的入口节点。
    let reach_from = portal_entry
        .as_ref()
        .map(|(_, position)| position)
        .unwrap_or(&from);
    let sky_zone = super::portal::is_sky_zone(&current, zone);
    let key_edge = !sky_zone && check_reachable(nodes, reach_from, x, y, entry_x, copper_vertical(pkg, &current))?;
    let module_before_move = current.get("module").cloned();
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_mechanics::check_move(&current)?;
        RuleError::reject_if(current["troop"]["hasExpeditionReturn"].as_bool() == Some(true), "请先确认派遣干员归队")?;
    }
    // 锁路扣费（rogue_3 的钥匙是抗干扰指数本身，官方 1703）。
    let key_spend = if key_edge {
        spend_route_key(pkg, &theme, &detail, &mut current)?
    } else {
        None
    };
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_mechanics::move_cost(&mut current);
        if key_spend.is_some() {
            run_counter_add(state, &["sarkaz", "openRoad"], 1);
        }
        super::rogue_4_upgrade::on_enter(state, pkg, &mut current, node_type, now)?;
    }
    super::portal::visit_sky(state, &mut current, zone, &node_index, false)?;
    let event_index = next_event_index(state)?;
    if theme == "rogue_3" && target.get("fts").is_none() {
        super::rogue_3_chaos::node_rewards(state, pkg, &detail, &mut current, node_type, x, now, event_index)?;
    }
    if theme == "rogue_5" {
        super::rogue_5_mechanics::on_enter(state, pkg, &mut current, zone, node_type)?;
        if target.get("fts").is_none() {
            super::rogue_5_copper::grant_nonbattle_rewards(state, pkg, &detail, &mut current, now)?;
            super::rogue_5_copper::agent::grant_node_rewards(
                state, pkg, &detail, &mut current, zone, &node_index, node_type, event_index, now,
            )?;
        }
    }
    let rogue_1_before = (theme == "rogue_1")
        .then(|| (current["buff"].clone(), current["inventory"].clone()));
    if theme == "rogue_1" {
        super::rogue_1_battle::node_enter(state, pkg, &detail, &mut current, zone, node_type, now, event_index)?;
    }
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_mechanics::on_node(state, pkg, &detail, &mut current, node_type, now, event_index)?;
    }
    let reward_keys = state
        .get(&["rlv2", "outer", &theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let sky_shop = theme == "rogue_5" && super::rogue_5_mechanics::is_sky_shop(&current, &zone_key, &node_index);
    let employ = theme == "rogue_6" && node_type == super::mercenary::NODE;
    let rogue_3_shelter = theme == super::rogue_3_story::THEME
        && super::rogue_3_story::portal_variation(&current, &zone_key) == Some("variation_shelter");
    let event = if theme == super::rogue_4_mechanics::THEME && node_type == super::rogue_4_mechanics::EV_ALCHEMY {
        let mut event = super::rogue_4_mechanics::open_alchemy(&current, event_index);
        event["content"]["alchemy"]["isEnd"] = json!(target["zone_end"].as_bool().unwrap_or(false));
        if super::rogue_4_era::alchemy_blocked(&current, now, event_index) {
            event["content"]["alchemy"]["canAlchemy"] = json!(false);
            crate::ext::ext_set(
                state, &["rlv2", "run", "sarkaz", "philosophyBlocked"], event["index"].clone(),
            )?;
        }
        event
    } else if node_type == EV_BATTLE_SHOP
        || node_type == EV_SHOP
        || employ
        || (theme == "rogue_6" && node_type == super::shop::ROGUE_6_SCRAP_SHOP)
    {
        let closed = shop_closed(state, &theme, node_type);
        let previous = if theme == "rogue_6" && !closed {
            crate::ext::ext_get(
                state,
                &["rlv2", "run", "scrapShops", &zone_key, &node_index],
            )
        } else {
            None
        };
        let shop = if sky_shop {
            let shop = super::rogue_5_mechanics::sky_shop(
                state,
                pkg,
                &current,
                &detail,
                &zone_key,
                &node_index,
                now,
            )?;
            super::rogue_5_mechanics::project_sky_shelf(&mut current, &zone_key, &node_index, &shop);
            shop
        } else if employ {
            super::shop::build_employ_shop(
                state, pkg, &detail, &current, zone, now, event_index, previous,
            )?
        } else if let Some(previous) = previous {
            previous
        } else if closed {
            // 战后原店沿用 pending 中的免费货架，后续空店不生成商品、不触发进店效果。
            json!({
                "id": format!("zone_{zone}_shop"),
                "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
                "goods": [], "hasBoss": false, "canBattle": false, "recycleCount": 0,
                "showRefresh": false, "refreshCnt": 0, "_done": false,
                "withdrawMethod": if theme == "rogue_2" { "exchange" } else { "fee_add" },
                "refreshMethod": if theme == "rogue_2" { "dice" } else { "direct" },
            })
        } else {
            if theme == "rogue_6" {
                super::shop::require_rogue_6_merchant_stock(node_type)?;
            }
            let mut shop = build_shop_content(
                state,
                &detail,
                pkg,
                &current,
                &theme,
                zone,
                &target,
                &reward_keys,
                now,
                event_index,
                super::shop::ShopRound::Direct(0),
                pool_config.as_ref(),
            )?;
            if theme == "rogue_1" {
                super::trader::open_rogue_1_bank(state, pkg, &current, &detail, &mut shop, now, event_index)?;
                super::rogue_1_battle::enter_shop(state, pkg, &mut current, &detail, &mut shop, now, event_index)?;
            }
            shop
        };
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE_SHOP",
            "content": { "battleShop": shop },
        })
    } else {
        let pinned_scene = crate::ext::ext_get(
            state,
            &[
                "rlv2",
                "portal",
                "pinnedScenes",
                &zone.to_string(),
                &node_index,
            ],
        );
        let rogue_2_scene = if theme == "rogue_2" {
            super::rogue_2_story::take_scene(state, &current, &zone_key, &node_index)?
        } else {
            None
        };
        let rogue_3_scene = (theme == super::rogue_3_story::THEME)
            .then(|| super::rogue_3_story::scene(state, &detail, &current, &zone_key, &node_index, &target, node_type, now))
            .flatten();
        let fate_scene = if theme == "rogue_6" {
            super::rogue_6_mechanics::fifth_floor_scene(state, zone, &node_index)?
                .or_else(|| super::rogue_6_story::stage_scene(state, &current, &target, node_type))
        } else if theme == super::rogue_4_mechanics::THEME {
            super::rogue_4_story::scene(state, &current, &target, zone, &node_index, now)
        } else if theme == "rogue_5" {
            super::rogue_5_mechanics::scene(state, &current, zone, &node_index, node_type)
        } else if theme == "rogue_1" {
            super::rogue_1_endings::scene(
                state, pkg, &current, zone, node_type, &node_index, pool_config.as_ref(),
            )?
        } else { rogue_3_scene.as_deref() };
        let duel_scene = if theme == "rogue_6" && node_type == 262_144 {
            match target["stage"].as_str() {
                Some("ro6_duel_1") => Some("scene_ro6_sala1_enter"),
                Some("ro6_duel_2") => Some("scene_ro6_sala2_enter"),
                _ => None,
            }
        } else {
            None
        };
        let sky_scene = sky_zone.then(|| super::portal::sky_scene(state, zone, &node_index)).flatten();
        let mut scene = if let Some(scene_id) = pinned_scene.as_ref().and_then(Value::as_str)
            .or(rogue_2_scene.as_deref()).or(fate_scene).or(duel_scene).or(sky_scene.as_deref())
        {
            super::choice::pinned_scene_content(
                &detail,
                &current,
                current.get("player").unwrap_or(&Value::Null),
                scene_id,
            )?
        } else {
            build_scene_content(
                pkg,
                state,
                &detail,
                &theme,
                node_type,
                &current,
                current.get("player").unwrap_or(&Value::Null),
                now,
                event_index,
                pool_config.as_ref(),
            )?
        };
        if theme == "rogue_6" {
            super::rogue_6_difficulty::project_exit_choices(pkg, &current, &mut scene);
            current["player"]["cursor"] = json!({"zone":zone,"position":to});
            super::rogue_6_story::filter_options(state, &detail, &current, &mut scene, now);
        }
        if theme == super::rogue_4_mechanics::THEME {
            super::rogue_4_story::filter_options(state, &current, &mut scene);
            if node_type == EV_WISH {
                super::rogue_4_wish::configure(
                    pkg, &detail, &current, &current["player"], &mut scene, now, event_index,
                )?;
            }
        }
        if theme == "rogue_5" {
            super::rogue_5_mechanics::filter_scene(state, pkg, &current, &mut scene);
            current["player"]["cursor"] = json!({"zone":zone,"position":to});
            super::rogue_5_copper::agent::add_entry(pkg, &detail, &current, &current["player"], &mut scene)?;
            super::rogue_5_copper::divine_project_options(
                state, pkg, &detail, &current, &current["player"], &mut scene, pool_config.as_ref(),
            );
        }
        if theme == super::rogue_3_story::THEME {
            super::rogue_3_story::filter_scene(state, &current, &mut scene);
        }
        super::scene::ensure_exit(&mut scene);
        json!({
            "index": format!("e_{event_index}"),
            "type": "SCENE",
            "content": { "scene": scene },
        })
    };
    let rest_heal = if target.get("fts").is_none() && node_type == EV_REST && matches!(theme.as_str(),"rogue_3"|"rogue_6") {
        let learned=super::development::run_nodes(state,&theme);
        native_growth::amount(pkg,&theme,learned.as_ref(),Growth::RestHeal,None)
            + native_growth::linked(pkg,&theme,learned.as_ref(),&current["game"],Growth::RestHeal,None)
    } else {0};
    {
        let player = current.get_mut("player").or_bad_request("当前没有进行中的集成战略对局")?;
        let mut trace = player.field_array("trace")
            .cloned()
            .unwrap_or_default();
        if let Some((_, position)) = &portal_entry {
            trace.push(json!({ "zone": zone, "position": position }));
        }
        let to = json!({ "x": x, "y": y });
        trace.push(json!({ "zone": zone, "position": to }));
        player["state"] = json!("PENDING");
        player["cursor"] = json!({ "zone": zone, "position": to });
        player["trace"] = Value::Array(trace);
        if theme == "rogue_2" {
            super::rogue_2_archive::node(state, node_type, &event["content"]["scene"])?;
        }
        player["pending"] = json!([event]);
        if theme == "rogue_2" {
            super::rogue_2_commission::enter(player, node_type, key_edge);
        }
        if theme == super::rogue_3_story::THEME && rogue_3_shelter {
            let hope = player["property"]["population"]["max"].i64_or_zero();
            player["property"]["population"]["max"] = json!(hope.saturating_add(2));
        }
        if rest_heal > 0 {
            add_hp(player, "current", rest_heal);
            clamp_hp_current(player);
        }
    }
    {
        if let Some((entry_index, _)) = &portal_entry {
            let entry_node = current
                .get_mut("map")
                .and_then(|map| map.get_mut("zones"))
                .and_then(|zones| zones.get_mut(&zone_key))
                .and_then(|zone| zone.get_mut("nodes"))
                .and_then(|nodes| nodes.get_mut(entry_index)).or_bad_request("传送区域入口节点不存在")?;
            if entry_node.get("fts").is_none() {
                entry_node["fts"] = json!(now);
            }
        }
        let node = current
            .get_mut("map")
            .and_then(|map| map.get_mut("zones"))
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|zone| zone.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(node_index.as_str())).or_bad_request("目标节点不存在")?;
        if node.get("fts").is_none() {
            node["fts"] = json!(now);
        }
        // 只有带迷雾的主题（节点本来就序列化 visibility）才在落点揭示为可见；
        // rogue_1/2/4/5 的节点没有 visibility 字段，官方存档里也不会因移动新增。
        if node.get("visibility").is_some() {
            node["visibility"] = json!(0);
            node["type"] = json!(node_type);
        }
    }
    if theme == "rogue_3" && target["fts"].i64_or_zero() == 0
        && super::rogue_3_totem::grant_node_rewards(state, pkg, &detail, &mut current, &target, now)?
    {
        state.save_present(&current, &["inventory", "buff"])?;
    }
    // moveTo 只额外揭示目标列（官方 1719/1725），不点亮下一列。
    {
        let mut map = current.get("map").cloned().or_bad_request("当前没有地图")?;
        recompute_fog(state, &zone_key, &mut map, &[x], Some(&json!({"x":x,"y":y})))?;
        current["map"] = map;
    }
    if theme == "rogue_2" {
        let inventory_before = current["inventory"].clone();
        super::rogue_2_combat::enter_nonbattle(state, pkg, &detail, &mut current, zone, node_type, now)?;
        if current["inventory"] != inventory_before {
            state.save_part("inventory", &current["inventory"])?;
        }
    }
    let mut player = common::player_from_current(&current)?;
    if theme == "rogue_1" {
        super::monthly::visit_node(state, pkg, node_type);
        super::rogue_1_opening::refresh_mission(state, pkg, &mut player);
    }
    if matches!(key_spend, Some(RouteKeySpend::Consumable)) {
        let cost = detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
        super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_COST", "KEY_POINT", cost);
    }
    if theme == "rogue_2" {
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
            super::rogue_2_modes::progress(pkg, &current, &mut player, "NODE_ENTER", name, 1);
        }
        super::collection::visit_node(state, pkg, now, node_type)?;
    }
    if theme == "rogue_3" {
        super::monthly::visit_node(state, pkg, node_type);
    }
    state.save_part("player", player)?;
    let map = current.get("map").cloned().or_bad_request("当前没有地图")?;
    state.save_part("map", map)?;
    if let Some(spend) = &key_spend {
        match spend {
            RouteKeySpend::Vision => {
                state.save_present(&current, &["module"])?;
            }
            RouteKeySpend::Consumable => {
                state.save_present(&current, &["inventory"])?;
            }
        }
    }
    state.save_changed(&current, "module", &module_before_move)?;
    super::rogue_4_challenge::update(state, pkg)?;
    if theme == super::rogue_4_mechanics::THEME {
        for section in ["inventory", "troop"] {
            if state.get(&["rlv2", "current", section]).as_ref() != current.get(section) {
                state.set_value(&["rlv2", "current", section], &current[section])?;
            }
        }
    }
    if theme == "rogue_5" {
        if current["map"]["zones"][&zone_key]["type"].as_str() != Some("SP") {
            super::monthly::visit_node(state, pkg, node_type);
        }
        super::training::nonbattle_node(state, &current, zone, &node_index, node_type)?;
        super::rogue_5_progress::update_challenge(state, pkg)?;
    }
    if let Some((buff, inventory)) = rogue_1_before {
        if current["buff"] != buff {
            state.save_part("buff", &current["buff"])?;
        }
        if current["inventory"] != inventory {
            state.save_part("inventory", &current["inventory"])?;
        }
    }
    Ok(())
}

pub(super) fn node_position_is(node: &Value, x: i64, y: i64) -> bool {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
        == Some(x)
        && node
            .get("pos")
            .and_then(|pos| pos.get("y"))
            .and_then(Value::as_i64)
            == Some(y)
}

// 「商路难行」随钱盒变化，只对当前节点生效，不能把临时通路写成永久地图边。
pub(super) fn copper_vertical(pkg: &Package, current: &Value) -> bool {
    current["game"]["theme"] == "rogue_5"
        && super::rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
            buff.key == "unlock_system" && buff.text("type").as_deref() == Some("MOVE_ADD_VERTICAL_PATH")
        })
}

pub(super) fn check_reachable(
    nodes: &Map<String, Value>,
    from: &Value,
    x: i64,
    y: i64,
    entry_x: i64,
    vertical: bool,
) -> RuleResult<bool> {
    match from {
        Value::Object(position) => {
            let (Some(cx), Some(cy)) = (
                position.field_i64("x"),
                position.field_i64("y"),
            ) else {
                return Err(RuleError::bad_request("当前位置无效"));
            };
            RuleError::reject_if(cx == x && cy == y, "已经在该节点")?;
            if nodes.values().any(|node| node_position_is(node, x, y) && node.get("fts").is_some()) {
                return Err(RuleError::bad_request("目标节点已经过"));
            }
            let current_node = nodes
                .values().find(|node| node_position_is(node, cx, cy)).or_bad_request("当前节点不存在")?;
            if vertical && cx == x && cy.abs_diff(y) == 1 {
                return Ok(false);
            }
            let next = current_node.field_array("next")
                .cloned()
                .unwrap_or_default();
            for edge in &next {
                if edge.field_i64("x") == Some(x)
                    && edge.field_i64("y") == Some(y)
                {
                    return Ok(edge.field_bool("key").unwrap_or(false));
                }
            }
            Err(RuleError::bad_request("目标节点不可达"))
        }
        _ => {
            RuleError::reject_if(x != entry_x, "新层入口只能选择第一列节点")?;
            Ok(false)
        }
    }
}

pub(super) fn clear_run_context(state: &mut PlayerState) -> RuleResult {
    for key in ["truth", "battle", "shopRefresh", "portal", "run"] {
        crate::ext::ext_remove(state, &["rlv2", key])?;
    }
    Ok(())
}

const EV_UNKNOWN: i64 = 256;
pub(super) const HIDE_BATTLE: i64 = 2;
const HIDE_INVISIBLE: i64 = 1;

/// A saved map is state, not a request to reroll. A grid also needs its matching
/// play-state and a recorded position; a column map starts before its first column.
pub(super) fn saved_floor_cursor(current: &Value, player: &Value, zone: i64, grid: bool) -> RuleResult<Option<Value>> {
    let Some(row) = current["map"]["zones"].get(zone.to_string()) else { return Ok(None) };
    let id = row.field_str("id").filter(|id| !id.is_empty()).or_bad_request("已有地图缺少区域标识，未重建")?;
    let nodes = row.field_object("nodes").filter(|nodes| !nodes.is_empty()).or_bad_request("已有地图缺少节点，未重建")?;
    RuleError::reject_if(row.field_i64("index").is_some_and(|index| index != zone), "已有地图的区域标识不符，未重建")?;
    let grid_nodes = if grid {
        let module = &current["module"]["gridZone"];
        RuleError::reject_if(!module.field_i64("stepRemain").is_some_and(|steps| steps >= 0), "已有网格缺少行动点，未重建")?;
        Some(module["zones"][id].field_object("nodes").filter(|nodes| !nodes.is_empty())
            .or_bad_request("已有地图缺少对应网格，未重建")?)
    } else { None };
    let mut cursors = player.get("cursor").into_iter()
        .chain(player.field_array("trace").into_iter().flatten().rev())
        .filter(|cursor| cursor.field_i64("zone") == Some(zone));
    if let Some(position) = cursors.find_map(|c| c.get("position").filter(|p| !p.is_null())) {
        let key = position.field_i64("x").filter(|x| *x >= 0).and_then(|x|
            x.checked_mul(100)?.checked_add(position.field_i64("y").filter(|y| (0..100).contains(y))?)
        ).map(|key| key.to_string()).or_bad_request("已有地图的游标无效，未重建")?;
        RuleError::reject_if(nodes.get(&key).is_none_or(|node| node["pos"]["x"] != position["x"] || node["pos"]["y"] != position["y"])
            || grid_nodes.is_some_and(|nodes| !nodes.contains_key(&key)), "已有地图的游标没有对应节点，未重建")?;
        return Ok(Some(json!({"zone":zone,"position":position})));
    }
    if grid {
        return Err(RuleError::bad_request("已有网格无可确认的入场位置，未重建"));
    }
    Ok(Some(json!({"zone":zone,"position":null})))
}

pub(super) fn truth_zone(state: &mut PlayerState, zone_key: &str) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone_key])
}

pub(super) fn generate_run_zone(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
) -> RuleResult<(Value, Option<Value>)> {
    generate_run_zone_inner(state, pkg, theme, zone, seed, false)
}

pub(super) fn return_to_rogue_1_floor(
    state: &mut PlayerState,
    pkg: &Package,
    zone: i64,
    seed: u64,
) -> RuleResult<(Value, Option<Value>)> {
    generate_run_zone_inner(state, pkg, "rogue_1", zone, seed, true)
}

fn generate_run_zone_inner(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
    returning: bool,
) -> RuleResult<(Value, Option<Value>)> {
    let config = Some(super::map::custom_floor_config(state, pkg, theme, zone, "区域地图")?);
    let pool_config = active_pool_config(state, theme)?;
    let investigation = (theme == super::rogue_3_story::THEME)
        .then(|| state.get(&["rlv2", "current"]))
        .flatten();
    if let Some(id) = investigation.as_ref().and_then(super::rogue_3_modes::investigation) {
        let detail = pkg.rogue_detail(theme).or_internal("萨米主题配置缺失")?;
        return crate::rlv2::map::generate_investigation(
            &detail, id, zone, seed, config.as_ref(), pool_config.as_ref(),
        );
    }
    let rogue_5_options = if theme == "rogue_5" {
        super::rogue_5_mechanics::floor_options(state, pkg)
    } else {
        Default::default()
    };
    let rogue_1 = if theme == "rogue_1" {
        Some(state.get(&["rlv2", "current"]).or_internal("古堡对局状态缺失")?)
    } else {
        None
    };
    let (mut generated, mut truth) = if let Some(current) = rogue_1.as_ref() {
        let detail = pkg.rogue_detail(theme).or_internal("古堡内容包缺失")?;
        let grade = current["game"]["equivalentGrade"].i64_or_zero();
        let predefined = current["game"]["predefined"].as_str();
        let generated = crate::rlv2::map::generate_rogue_1_zone(
            &detail, zone, seed, config.as_ref(), grade, predefined, returning,
        )?;
        (generated, None)
    } else if theme == "rogue_2" && zone > 1 {
        let current = state.get(&["rlv2", "current"]).or_internal("水月对局状态缺失")?;
        let detail = pkg.rogue_detail(theme).or_internal("水月主题配置缺失")?;
        let variations = super::rogue_2_combat::floor_variations(&detail, &current, zone, seed);
        (crate::rlv2::map::generate_rogue_2_run_zone(&detail, zone, seed, config.as_ref(), variations), None)
    } else {
        crate::rlv2::map::generate_zone(pkg, theme, zone, seed, config.as_ref(), rogue_5_options)?
    };
    if let Some(pool_config) = pool_config.as_ref() {
        if let Some(detail) = pkg.rogue_detail(theme) {
            crate::rlv2::map::apply_stage_pool_config(
                &mut generated,
                truth.as_mut(),
                &detail,
                theme,
                zone,
                seed,
                pool_config,
            );
        }
    }
    if let Some(current) = rogue_1.as_ref() {
        super::rogue_1_endings::set_floor_boss(pkg, current, &mut generated, zone)?;
        truth = crate::rlv2::map::mask_rogue_1_zone(&mut generated, zone);
    }
    Ok((generated, truth))
}

pub(super) fn truth_node(
    state: &mut PlayerState,
    zone_key: &str,
    node_index: &str,
) -> Option<(i64, Option<String>)> {
    let zone = truth_zone(state, zone_key)?;
    let node = zone.get("nodes")?.get(node_index)?;
    let ty = node.field_i64("type")?;
    let stage = node.field_str("stage")
        .map(str::to_string);
    Some((ty, stage))
}

pub(super) fn vision_value(module: &Value) -> i64 {
    module
        .get("vision")
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn current_vision(current: &Value) -> i64 {
    current.get("module").map(vision_value).unwrap_or(0)
}

pub(super) fn vision_max(pkg: &Package, theme: &str) -> Option<i64> {
    let module = pkg.rogue_module(theme)?;
    let vision = module.table("Vision")?;
    vision.table("ModuleConsts")?.i64("MaxVision")
}

pub(super) fn set_vision_value(module: &mut Value, value: i64, max: Option<i64>) {
    let vision = some_or!(module.get_mut("vision").and_then(Value::as_object_mut), return);
    let value = value.max(0);
    let value = match max {
        Some(max) => value.min(max.max(0)),
        None => value,
    };
    vision.insert("value".into(), json!(value));
    if let Some(max) = max {
        vision.insert("isMax".into(), json!(value >= max));
    }
}

pub(super) fn node_pos_x(node: &Value) -> Option<i64> {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
}

/// 层内已访问列：列内任一节点 fts>0（官方已访问列不回退）。
fn visited_columns(nodes: &Map<String, Value>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for node in nodes.values() {
        if node.field_i64("fts").unwrap_or(0) > 0 {
            if let Some(x) = node_pos_x(node) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
    }
    out
}

/// 层内 BOSS 列：shadow 真实 type 含 BATTLE_BOSS（官方任意时刻 BOSS 列可见）。
fn boss_columns(truth: &Value) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    let nodes = some_or!(truth.field_object("nodes"), return out);
    for (index, node) in nodes {
        let ty = node.field_i64("type").unwrap_or(0);
        if ty & 0b100 == 0 {
            continue;
        }
        let x = some_or!(index.parse::<i64>().ok().map(|value| value / 100), continue);
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// 官服 1701→1703 显示可见性会回退，已访问列与首领列除外。
pub(super) fn recompute_fog(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    visible_columns: &[i64],
    cursor: Option<&Value>,
) -> RuleResult<bool> {
    let is_portal_zone = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("zone_s_"));
    let truth = some_or!(truth_zone(state, zone_key), return Ok(false));
    if current_theme(state).as_deref() == Some("rogue_1") {
        let zone = some_or!(map.get_mut("zones").and_then(|zones| zones.get_mut(zone_key)), return Ok(false));
        let position = zone["nodes"].object_values()
            .filter(|node| node.get("fts").is_some())
            .max_by_key(|node| (node["fts"].i64_or_zero(), node_pos_x(node)))
            .and_then(|node| node.get("pos")).cloned();
        return Ok(crate::rlv2::map::refresh_rogue_1_fog(zone, &truth, position.as_ref()));
    }
    let truth_nodes = truth.field_object("nodes")
        .cloned()
        .unwrap_or_default();
    let Some(nodes) = map
        .get_mut("zones")
        .and_then(|zones| zones.get_mut(zone_key))
        .and_then(|zone| zone.get_mut("nodes"))
        .and_then(Value::as_object_mut)
    else {
        return Ok(false);
    };
    let before = Value::Object(nodes.clone());
    let visited = visited_columns(nodes);
    let boss = boss_columns(&truth);
    let entry = nodes.values().filter_map(node_pos_x).min();
    let next = cursor.and_then(|pos| nodes.values().find(|node| &node["pos"] == pos))
        .and_then(|node| node["next"].as_array()).cloned().unwrap_or_default();
    for (index, node) in nodes.iter_mut() {
        let x = some_or!(node_pos_x(node), continue);
        let has_visibility = node.get("visibility").is_some();
        let truth_node = truth_nodes.get(index);
        let real_ty = truth_node
            .and_then(|value| value.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or_else(|| node.field_i64("type").unwrap_or(0));
        let visible = visible_columns.contains(&x) || visited.contains(&x) || boss.contains(&x)
            || truth_node.and_then(|node| node["totemVisible"].as_bool()).unwrap_or(false);
        if visible {
            node["type"] = json!(real_ty);
            if has_visibility {
                node["visibility"] = json!(if !visited.contains(&x)
                    && super::rogue_3_totem::has_effect(node, "node_effect_B_E1_a") { 3 } else { 0 });
            }
            if is_portal_zone && real_ty == EV_EXPEDITION {
                if node.get("attach").is_none() {
                    node["attach"] = json!(["node_effect_B_E5_a"]);
                }
            }
            let playable = boss.contains(&x) || node.get("fts").is_some()
                || (cursor.is_none() && Some(x) == entry)
                || next.iter().any(|edge| edge["x"] == node["pos"]["x"] && edge["y"] == node["pos"]["y"]);
            if playable && node.get("stage").is_none()
                && (real_ty & 0b111 != 0 || matches!(real_ty, EV_BATTLE_SHOP | EV_SHOP))
            {
                if let Some(stage) = truth_node
                    .and_then(|value| value.get("stage"))
                    .and_then(Value::as_str)
                {
                    node["stage"] = json!(stage);
                }
            }
        } else {
            let kind = if real_ty & 0b111 != 0 {
                HIDE_BATTLE
            } else {
                HIDE_INVISIBLE
            };
            node["type"] = json!(EV_UNKNOWN);
            if has_visibility {
                node["visibility"] = json!(kind);
            }
            if node.as_object_mut().and_then(|object| object.remove("stage")).is_some() {
                state.remove_value_with_delta(&[
                    "rlv2", "current", "map", "zones", zone_key, "nodes", index, "stage",
                ])?;
            }
        }
    }
    Ok(Value::Object(nodes.clone()) != before)
}

fn reveal_entry_layer(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    vision: i64,
) -> RuleResult<bool> {
    let Some(nodes) = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
    else {
        return Ok(false);
    };
    let entry_x = nodes.values().filter_map(node_pos_x).min().unwrap_or(0);
    let count = (vision - 1).max(1);
    let visible: Vec<i64> = (entry_x..entry_x + count).collect();
    recompute_fog(state, zone_key, map, &visible, None)
}

pub(super) fn refresh_cursor_fog(state: &mut PlayerState, current: &mut Value) -> RuleResult {
    let Some(zone) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    if zone <= 0 {
        return Ok(());
    }
    if current["game"]["theme"].as_str() == Some(super::rogue_3_story::THEME)
        && current["player"]["cursor"]["position"].is_null()
    {
        let vision = current_vision(current);
        if let Some(map) = current.get_mut("map") {
            reveal_entry_layer(state, &zone.to_string(), map, vision)?;
        }
        return Ok(());
    }
    let Some(cx) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("position"))
        .and_then(|position| position.get("x"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    let mut map = some_or!(current.get("map").cloned(), return Ok(()));
    let vision = current_vision(current);
    let visible: Vec<i64> = (cx..cx + vision.max(1)).collect();
    recompute_fog(
        state, &zone.to_string(), &mut map, &visible, current.pointer("/player/cursor/position"),
    )?;
    current["map"] = map;
    Ok(())
}

pub(super) enum RouteKeySpend {
    Vision,
    Consumable,
}

/// rogue_3 的钥匙消耗 module.vision，其余主题消耗背包道具。
pub(super) fn spend_route_key(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
) -> RuleResult<Option<RouteKeySpend>> {
    let game_const = detail.table("GameConst");
    let item_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("UnlockRouteItemId"))
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(None);
    }
    let count = game_const
        .as_ref()
        .and_then(|consts| consts.i64("UnlockRouteItemCount"))
        .unwrap_or(1)
        .max(1);
    if item_id.ends_with("_vision") {
        let module = some_or!(current.get("module"), return Ok(None));
        let have = vision_value(module);
        RuleError::reject_if(have < count, "钥匙不足，无法开启该路线")?;
        super::rogue_3_chaos::change_vision(current, pkg, -count);
        return Ok(Some(RouteKeySpend::Vision));
    }
    if theme == super::rogue_4_mechanics::THEME && item_id == super::rogue_4_mechanics::IDEA {
        super::rogue_4_mechanics::consume_item(current, &item_id, count)?;
        return Ok(Some(RouteKeySpend::Vision));
    }
    let have = current
        .get("inventory")
        .and_then(|inventory| inventory.get("consumable"))
        .and_then(|consumable| consumable.get(&item_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    RuleError::reject_if(have < count, "钥匙不足，无法开启该路线")?;
    consumable_add(current, &item_id, -count);
    Ok(Some(RouteKeySpend::Consumable))
}
