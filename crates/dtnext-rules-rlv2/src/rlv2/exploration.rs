use super::*;

/// 开局前置事件可单独消费，处理后仍处于 INIT。实际进层时才生成地图与游标。
pub fn finish_event(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> Result<Vec<Value>, RuleError> {
    let theme = common::require_theme(state)?;
    if theme == "rogue_6" {
        return super::blackstream_opening::finish_event(state, pkg, now);
    }
    if theme == "rogue_1" && super::phantom_opening::finish_initial_event(state, pkg, now)? {
        return Ok(Vec::new());
    }
    let mut player = common::require_player(state)?;
    if player.get("state").and_then(Value::as_str) != Some("INIT") {
        return Err(RuleError::bad_request("集成战略对局已进入地图"));
    }
    let pending = common::pending_slice(&player);
    if theme == "rogue_3" {
        let current = state.get(&["rlv2", "current"]).unwrap_or_default();
        if let Some(pushes) = super::sami_modes::finish_opening(state, pkg, now, current)? {
            return Ok(pushes);
        }
    }
    let first = pending.first().and_then(|event| event["type"].as_str());
    if theme == "rogue_5" {
        let current = state.get(&["rlv2", "current"]).unwrap_or_default();
        if matches!(current["game"]["mode"].as_str(), Some("CHALLENGE" | "MONTH_TEAM")) {
            if matches!(first, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
                return super::jiyuan_progress::finish_opening_event(state, pkg, now, current, player);
            }
        }
        super::recruit::require_initial_tickets(pending, &current)?;
    }
    if theme == super::sarkaz_mechanics::THEME {
        let current = super::sarkaz_mechanics::current(state)?;
        match first {
            Some("GAME_INIT_TEAM") => {
                super::sarkaz_mechanics::finish_narrator(state, pkg, current)?;
                return Ok(Vec::new());
            }
            Some("GAME_INIT_MODE_RELIC") => {
                super::sarkaz_progress::finish_initial_holdings(state, pkg, now, current)?;
                return Ok(Vec::new());
            }
            _ => {}
        }
        super::recruit::require_initial_tickets(pending, &current)?;
    }
    let current = state.get(&["rlv2", "current"]).unwrap_or_default();
    let special = theme == "rogue_2"
        && matches!(current["game"]["mode"].as_str(), Some("CHALLENGE" | "MONTH_TEAM"));
    if special && matches!(first, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
        return super::caerula_modes::finish_opening_event(state, pkg, now, current, player);
    }
    if theme == "rogue_2" {
        super::recruit::require_initial_tickets(pending, &current)?;
    }
    let mode_relic = first == Some("GAME_INIT_MODE_RELIC");
    if mode_relic {
        if let Some(events) = player["pending"].as_array_mut() {
            events.remove(0);
        }
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(Vec::new());
    }
    let consumed = pending.len() as i64;
    let event_seq = crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]).unwrap_or(consumed);
    let mode_grade = state
        .get(&["rlv2", "current", "game", "modeGrade"])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    let map_seed = seed(now, &theme, &mode_grade.to_string());
    let (generated, truth) = generate_run_zone(state, pkg, &theme, 1, map_seed)?;
    let mut map = state
        .get(&["rlv2", "current", "map"])
        .unwrap_or_else(|| json!({ "zones": {} }));
    if map.get("zones").and_then(Value::as_object).is_none() {
        map["zones"] = json!({});
    }
    merge_generated_zones(&mut map, &generated);
    // 迷雾主题：难度 >=12 进层先 -1，再按新 vision 揭示入口列（官方 1671 grade15→vision2 仅 x0）。
    let mut module = state
        .get(&["rlv2", "current", "module"])
        .unwrap_or_else(|| json!({}));
    if theme == super::sarkaz_mechanics::THEME {
        let mut current = super::sarkaz_mechanics::current(state)?;
        super::sarkaz_story::configure_floor(state, &current, 1, &mut map);
        super::sarkaz_challenge::configure_floor(pkg, &current, 1, &mut map["zones"]["1"], map_seed);
        super::sarkaz_refresh::project(state, pkg, &current, &mut map["zones"]["1"]);
        super::sarkaz_mechanics::on_floor(state, pkg, &mut current, &mut player, 1, now)?;
        module = current["module"].take();
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
    } else if theme == "rogue_2" {
        super::caerula_progress::note_zone(state, &current, 1)?;
        super::caerula_difficulty::grant_floor_dice(pkg, &current, &mut module);
    } else if theme == "rogue_3" {
        let mut current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        current["player"] = player;
        super::sami_chaos::enter_zone(&mut current, pkg, 1);
        super::sami_progress::enter_zone(state, pkg, &mut current, 1);
        super::sami_chaos::record_changes(state, pkg, &current, now)?;
        player = current["player"].take();
        module = current["module"].take();
    }
    if truth.is_some() {
        crate::ext::ext_set(
            state,
            &["rlv2", "truth", "1"],
            truth.clone().unwrap_or(Value::Null),
        )?;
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
    super::caerula_modes::progress(pkg, &current, &mut player, "ZONE_ENTER", "", 1);
    player["trace"] = json!([]);
    player["pending"] = Value::Array(next_pending);
    if theme == "rogue_1" {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "exploring"], 1)?;
        crate::ext::ext_set_i64(state, &["rlv2", "run", "items"], 0)?;
        super::phantom_opening::refresh_mission(state, pkg, &mut player);
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    if special {
        super::caerula_modes::record_month_floor(state, &current, pkg, 1)?;
    }
    state.set_value(&["rlv2", "current", "map"], map)?;
    state.set_value(&["rlv2", "current", "module"], module)?;
    set_event_seq(state, next_seq)?;
    super::sarkaz_challenge::update(state, pkg)?;
    if theme == "rogue_5" {
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, &theme)
            .ok_or_else(|| RuleError::internal("界园内容包缺失"))?;
        if let Some(mut current) = state.get(&["rlv2", "current"]) {
            run_counter_add(state, &["enteredZones", "zone_1"], 1);
            super::jiyuan_progress::record_month_floor(state, pkg, &current, 1)?;
            let event = super::jiyuan_copper::enter_floor(state, pkg, &mut current, now, 1)?;
            current["player"]["pending"] = json!([event]);
            current["player"]["state"] = json!("PENDING");
            state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
            state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
            super::recruit::reward_stashed_recruit_on_floor(
                state,
                pkg,
                &detail,
                &mut current,
                1,
                now,
            )?;
            state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
        }
    }
    super::sami_modes::refresh_investigation_tasks(state, pkg)?;
    Ok(Vec::new())
}

/// 确认预测（/rlv2/confirmPredict）。
///
/// 官方 15 份抓包：请求恒空体，响应只有 `playerDataDelta`，`modified.rlv2.current` 只含
/// `player`/`record`/`map`；状态从 `PENDING` + `pending=[PREDICT]` 变为 `WAIT_MOVE` + `pending=[]`，
/// 其余 player 字段不变。本实现只写 `current.player`（record/map 与进层时相同，属上下文节）。
pub fn confirm_predict(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut player = common::require_player(state)?;
    common::ensure_active(&player)?;
    let mut pending = common::pending_events(&player);
    if pending.first().and_then(|event| event["type"].as_str()) != Some("PREDICT") {
        return Err(RuleError::bad_request("当前没有待确认的预测"));
    }
    pending.remove(0);
    player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

/// `/rlv2/readEndingChange`：确认玩家已看过结局变化提示。
///
/// 官方抓包（2025-01-20T09-51-25-506Z）请求为空，响应只写 current.player：
/// `chgEnding=true → false`、`state=WAIT_MOVE`，pending/cursor/trace 均不变。
pub fn read_ending_change(state: &mut PlayerState) -> Result<bool, RuleError> {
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
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(true)
}

/// `/rlv2/confirmZoneReward`：消费区域奖励展示通知。
///
/// 官方抓包里 `zoneReward` 是在物品已经入包后的纯展示队列；确认接口不发奖、
/// 只删除对应的展示键，保留当前事件队列和行动状态。
pub fn confirm_zone_reward(state: &mut PlayerState, item_type: &str) -> Result<bool, RuleError> {
    if item_type.is_empty() {
        return Err(RuleError::bad_request("区域奖励类型不能为空"));
    }
    common::ensure_active(&common::require_player(state)?)?;
    state.remove_value_with_delta(&["rlv2", "current", "player", "zoneReward", item_type])
        .map_err(Into::into)
}

/// 重掷后的战斗关卡：内容包 Stages 顺序是唯一池来源。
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
        let Some(stage) = stages.table(i).and_then(|row| row.str("Key")) else {
            continue;
        };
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

/// 刷新使用内容包分区候选与本局分队、藏品的权重和成本。
pub fn reroll_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    node_index: &str,
) -> Result<bool, RuleError> {
    let theme = common::require_theme(state)?;
    if theme == "rogue_5" && !node_index.is_empty() {
        return super::jiyuan_copper::reroll_node(state, pkg, node_index);
    }
    if theme != "rogue_4" || node_index.is_empty() {
        return Ok(false);
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Ok(false);
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(player) = current.get("player") else {
        return Ok(false);
    };
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE")
        || player
            .get("pending")
            .and_then(Value::as_array)
            .is_some_and(|pending| !pending.is_empty())
    {
        return Ok(false);
    }
    let Some(zone) = player.pointer("/cursor/zone").and_then(Value::as_i64) else {
        return Ok(false);
    };
    let Some(zones) = current.pointer("/map/zones").and_then(Value::as_object) else {
        return Ok(false);
    };
    let Some((zone_key, map_zone)) = zones.iter().find(|(key, value)| {
        key.as_str() == zone.to_string() || value.get("index").and_then(Value::as_i64) == Some(zone)
    }) else {
        return Ok(false);
    };
    let Some(zone_id) = map_zone.get("id").and_then(Value::as_str) else {
        return Ok(false);
    };
    let Some(mut node) = map_zone.pointer(&format!("/nodes/{node_index}")).cloned() else {
        return Ok(false);
    };
    let Some(current_type) = node.get("type").and_then(Value::as_i64) else {
        return Ok(false);
    };
    if matches!(current_type, 4 | 8_192 | 32_768 | 65_536 | 131_072) || node["fts"].is_i64() {
        return Ok(false);
    }
    let Some(refresh) = node.get("refresh").and_then(Value::as_object) else {
        return Ok(false);
    };
    let used_count = refresh
        .get("usedCount")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let base = i64::from(super::sarkaz_challenge::id(&current) != Some(5));
    let max_count = base + super::sarkaz_mechanics::buff_amount(pkg, &current, "add_node_refresh_count", "count");
    if used_count >= max_count {
        return Ok(false);
    }
    let shop = (current_type != EV_BATTLE_SHOP)
        .then(|| super::sarkaz_refresh::forced_shop(state, pkg, &current, zone_id)).flatten();
    let cost = shop.unwrap_or_else(|| super::sarkaz_refresh::cost(pkg, &current, used_count));
    let cost_item_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("RefreshNodeItemId"))
        .unwrap_or_default()
        .to_string();
    if cost > 0 && cost_item_id.is_empty() {
        return Ok(false);
    }

    // 先规划成本；任一资源不足都在写状态前失败。
    let mut fragment_slots = Vec::new();
    let mut consumable_debit = 0i64;
    if cost > 0 {
        let fragments = current
            .pointer("/module/fragment/fragments")
            .and_then(Value::as_object);
        let mut slots: Vec<String> = fragments
            .map(|map| {
                map.iter()
                    .filter(|(_, row)| {
                        row.get("id").and_then(Value::as_str) == Some(cost_item_id.as_str())
                            && row.get("used").and_then(Value::as_bool) != Some(true)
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
        .or_else(|| super::sarkaz_story::forced_reroll(&current, zone_id))
        .or_else(|| super::sarkaz_refresh::pick(state, pkg, &detail, &current, zone_id, current_type, &mut rng))
    else {
        return Ok(false);
    };
    let floor = super::sarkaz_story::stage_pool_floor(&current, zone);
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
            refresh.insert("cost".into(), json!(super::sarkaz_refresh::cost(pkg, &current, used_count + 1)));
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
        let have = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, (have - consumable_debit).max(0))?;
    }
    let mut current = super::sarkaz_mechanics::current(state)?;
    if shop.is_some() {
        super::sarkaz_refresh::mark_shop_used(state, zone_id)?;
    }
    if shop.is_some() || (next_type == EV_REST && super::sarkaz_upgrade::unlocked(&current, "REST", "node_update_5")) {
        super::sarkaz_refresh::refresh_projection(state, pkg, &mut current);
        state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
    }
    state.set_i64(&["rlv2", "current", "module", "fragment", "totalWeight"], super::sarkaz_mechanics::total_weight(&current))?;
    Ok(true)
}

/// 普通移动（/rlv2/moveTo）。
///
/// 官方口径（docs/research/rlv2-move-scene.md §1）：
/// - 只有 WAIT_MOVE 且 pending 为空时客户端才发；响应是标准 delta，只写
///   `rlv2.current.player` 与 `rlv2.current.map`；
/// - 同层推进：to 必须在当前节点 next 内；key=true 的竖边要扣
///   gameConst.UnlockRouteItemId × UnlockRouteItemCount（不足拒绝）；新层入口
///   （cursor.position=null）只能选该层最小 x 列（抓包主题为 x=0）；
/// - 落点节点补 fts（首次）与 visibility=0，cursor=to、trace 追加、state=PENDING，
///   事件序号取自服务端计数器 `dnExt.rlv2.eventSeq`。
/// - 战斗节点不能走 moveTo（客户端会走 /rlv2/moveAndBattleStart），这里显式 400；
/// - 落点事件只有两种形状：BATTLE_SHOP（商店）与 SCENE（其余事件）。
///
/// 场景与商店按 (now, theme, type, event_index) 抽样，完整结果随 pending 保存。
pub fn move_to(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
) -> Result<(), RuleError> {
    match current_theme(state).as_deref() {
        Some("rogue_6") => Err(RuleError::bad_request("黑流树海必须使用网格移动")),
        Some("rogue_2" | "rogue_3" | "rogue_5" | super::sarkaz_mechanics::THEME) => {
            let mut candidate = state.fork();
            move_to_event(&mut candidate, pkg, now, to)?;
            super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
            *state = candidate;
            Ok(())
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
) -> Result<(), RuleError> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let mut current = common::require_current(state)?;
    {
        let Some(player) = current.get("player") else {
            return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
        };
        if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
            return Err(RuleError::bad_request("当前不处于可移动状态"));
        }
        let busy = player
            .get("pending")
            .and_then(Value::as_array)
            .map(|pending| !pending.is_empty())
            .unwrap_or(false);
        if busy {
            return Err(RuleError::bad_request("当前还有未处理的事件"));
        }
    }
    let (zone, from) = {
        let Some(cursor) = current
            .get("player")
            .and_then(|player| player.get("cursor"))
        else {
            return Err(RuleError::bad_request("当前不在地图层"));
        };
        let zone = cursor.get("zone").and_then(Value::as_i64).unwrap_or(0);
        if zone <= 0 {
            return Err(RuleError::bad_request("当前不在地图层"));
        }
        (zone, cursor.get("position").cloned().unwrap_or(Value::Null))
    };
    let (Some(x), Some(y)) = (
        to.get("x").and_then(Value::as_i64),
        to.get("y").and_then(Value::as_i64),
    ) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let detail = common::theme_detail(pkg, &theme)?;
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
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
        .map(|(index, _)| index.clone())
        .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
    let target = nodes
        .get(&node_index)
        .cloned()
        .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
    // 迷雾节点以服务端私有 shadow 的真实类型判定（公开 type=256 无信息量）。
    let truth = truth_node(state, &zone_key, &node_index);
    let public_type = target.get("type").and_then(Value::as_i64).unwrap_or(0);
    let node_type = truth.as_ref().map(|(ty, _)| *ty).unwrap_or(public_type);
    let hidden_battle = target.get("visibility").and_then(Value::as_i64) == Some(HIDE_BATTLE);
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
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::check_move(&current)?;
        if current["troop"]["hasExpeditionReturn"].as_bool() == Some(true) {
            return Err(RuleError::bad_request("请先确认派遣干员归队"));
        }
    }
    // 锁路扣费（rogue_3 的钥匙是抗干扰指数本身，官方 1703）。
    let key_spend = if key_edge {
        spend_route_key(pkg, &theme, &detail, &mut current)?
    } else {
        None
    };
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::move_cost(&mut current);
        if key_spend.is_some() {
            run_counter_add(state, &["sarkaz", "openRoad"], 1);
        }
        super::sarkaz_upgrade::on_enter(state, pkg, &mut current, node_type, now)?;
    }
    super::portal::visit_sky(state, &mut current, zone, &node_index, false)?;
    // 落点事件（BATTLE_SHOP / SCENE）。银行档位从 outer[theme].bank.reward 读。
    let event_index = next_event_index(state)?;
    if theme == "rogue_3" && target.get("fts").is_none() {
        super::sami_chaos::node_rewards(state, pkg, &detail, &mut current, node_type, x, now, event_index)?;
    }
    if theme == "rogue_5" {
        super::jiyuan_mechanics::on_enter(state, &mut current, zone, node_type)?;
        if target.get("fts").is_none() {
            super::jiyuan_copper::grant_nonbattle_rewards(state, pkg, &detail, &mut current, now)?;
        }
        super::jiyuan_copper::agent::grant_node_rewards(
            state, pkg, &detail, &mut current, zone, &node_index, event_index, now,
        )?;
    }
    let phantom_before = (theme == "rogue_1")
        .then(|| (current["buff"].clone(), current["inventory"].clone()));
    if theme == "rogue_1" {
        super::phantom_battle::node_enter(state, pkg, &detail, &mut current, zone, node_type, now, event_index)?;
    }
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::on_node(state, pkg, &detail, &mut current, node_type, now, event_index)?;
    }
    let reward_keys = state
        .get(&["rlv2", "outer", &theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let sky_shop = theme == "rogue_5" && super::jiyuan_mechanics::is_sky_shop(&current, &zone_key, &node_index);
    let employ = theme == "rogue_6" && node_type == super::mercenary::NODE;
    let sami_shelter = theme == super::sami_story::THEME
        && super::sami_story::portal_variation(&current, &zone_key) == Some("variation_shelter");
    let event = if theme == super::sarkaz_mechanics::THEME && node_type == super::sarkaz_mechanics::EV_ALCHEMY {
        let mut event = super::sarkaz_mechanics::open_alchemy(&current, event_index);
        event["content"]["alchemy"]["isEnd"] = json!(target["zone_end"].as_bool().unwrap_or(false));
        if super::sarkaz_era::alchemy_blocked(&current, now, event_index) {
            event["content"]["alchemy"]["canAlchemy"] = json!(false);
            crate::ext::ext_set(
                state, &["rlv2", "run", "sarkaz", "philosophyBlocked"], event["index"].clone(),
            )?;
        }
        event
    } else if node_type == EV_BATTLE_SHOP
        || node_type == EV_SHOP
        || employ
        || (theme == "rogue_6" && node_type == super::shop::RL06_SCRAP_SHOP)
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
            let shop = super::jiyuan_mechanics::sky_shop(
                state,
                pkg,
                &current,
                &detail,
                &zone_key,
                &node_index,
                now,
            )?;
            super::jiyuan_mechanics::project_sky_shelf(&mut current, &zone_key, &node_index, &shop);
            shop
        } else if employ {
            super::shop::build_employ_shop(
                state, pkg, &detail, &current, zone, now, event_index, previous,
            )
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
            );
            if theme == "rogue_1" {
                super::trader::open_phantom_bank(state, &current, &detail, &mut shop, now, event_index)?;
                super::phantom_battle::enter_shop(state, pkg, &mut current, &detail, &mut shop, now, event_index)?;
            }
            if theme == "rogue_6" {
                let lost = super::shop::configure_rl06_shop(
                    state,
                    pkg,
                    &current,
                    &detail,
                    &mut shop,
                    &zone_key,
                    &node_index,
                    node_type,
                    now,
                    event_index,
                    0,
                );
                if lost != 0 {
                    crate::ext::ext_set_i64(
                        state,
                        &["rlv2", "run", "storeroomShops", &zone_key, &node_index],
                        lost as i64,
                    )?;
                }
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
        let caerula_scene = if theme == "rogue_2" {
            super::caerula_story::take_scene(state, &current, &zone_key, &node_index)?
        } else {
            None
        };
        let sami_scene = (theme == super::sami_story::THEME)
            .then(|| super::sami_story::scene(state, &detail, &current, &zone_key, &node_index, &target, node_type, now))
            .flatten();
        let fate_scene = if theme == "rogue_6" {
            super::blackstream_mechanics::fifth_floor_scene(state, zone, &node_index)
                .or_else(|| super::blackstream_story::stage_scene(state, &current, &target, node_type))
        } else if theme == super::sarkaz_mechanics::THEME {
            super::sarkaz_story::scene(state, &current, &target, zone, &node_index, now)
        } else if theme == "rogue_5" {
            super::jiyuan_mechanics::scene(state, &current, zone, &node_index, node_type)
        } else if theme == "rogue_1" {
            super::phantom_endings::scene(
                state, &current, zone, node_type, &node_index, pool_config.as_ref(),
            )?
        } else { sami_scene.as_deref() };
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
            .or(caerula_scene.as_deref()).or(fate_scene).or(duel_scene).or(sky_scene.as_deref())
        {
            super::choice::pinned_scene_content(
                &detail,
                &current,
                current.get("player").unwrap_or(&Value::Null),
                scene_id,
            )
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
            super::blackstream_difficulty::project_exit_choices(pkg, &current, &mut scene);
            current["player"]["cursor"] = json!({"zone":zone,"position":to});
            super::blackstream_story::filter_options(state, &detail, &current, &mut scene, now);
        }
        if theme == super::sarkaz_mechanics::THEME {
            super::sarkaz_story::filter_options(state, &current, &mut scene);
            if node_type == EV_WISH {
                super::sarkaz_wish::configure(
                    pkg, &detail, &current, &current["player"], &mut scene, now, event_index,
                )?;
            }
        }
        if theme == "rogue_5" {
            super::jiyuan_mechanics::filter_scene(state, &current, &mut scene);
            current["player"]["cursor"] = json!({"zone":zone,"position":to});
            super::jiyuan_copper::agent::add_entry(pkg, &current, &mut scene);
            super::jiyuan_copper::divine_project_options(
                state, pkg, &detail, &current, &current["player"], &mut scene, pool_config.as_ref(),
            );
        }
        if theme == super::sami_story::THEME {
            super::sami_story::filter_scene(state, &current, &mut scene);
        }
        super::scene::ensure_exit(&mut scene);
        json!({
            "index": format!("e_{event_index}"),
            "type": "SCENE",
            "content": { "scene": scene },
        })
    };
    {
        let Some(player) = current.get_mut("player") else {
            return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
        };
        let mut trace = player
            .get("trace")
            .and_then(Value::as_array)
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
            super::caerula_archive::node(state, node_type, &event["content"]["scene"])?;
        }
        player["pending"] = json!([event]);
        if theme == "rogue_2" {
            super::caerula_commission::enter(player, node_type, key_edge);
        }
        if theme == super::sami_story::THEME && sami_shelter {
            let hope = player.pointer("/property/population/max").and_then(Value::as_i64).unwrap_or(0);
            player["property"]["population"]["max"] = json!(hope.saturating_add(2));
        }
        if theme == "rogue_6" && node_type == EV_REST {
            let unlocked = super::development::run_unlocked(state);
            if target.get("fts").is_none() && buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_31") {
                add_hp(player, "current", 3);
                clamp_hp_current(player);
            }
        }
    }
    {
        if let Some((entry_index, _)) = &portal_entry {
            let entry_node = current
                .get_mut("map")
                .and_then(|map| map.get_mut("zones"))
                .and_then(|zones| zones.get_mut(&zone_key))
                .and_then(|zone| zone.get_mut("nodes"))
                .and_then(|nodes| nodes.get_mut(entry_index))
                .ok_or_else(|| RuleError::bad_request("传送区域入口节点不存在"))?;
            if entry_node.get("fts").is_none() {
                entry_node["fts"] = json!(now);
            }
        }
        let node = current
            .get_mut("map")
            .and_then(|map| map.get_mut("zones"))
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|zone| zone.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(node_index.as_str()))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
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
    if theme == "rogue_3" && target["fts"].as_i64().unwrap_or(0) == 0
        && super::sami_totem::grant_node_rewards(state, pkg, &detail, &mut current, &target, now)?
    {
        for part in ["inventory", "buff"] {
            if let Some(value) = current.get(part).cloned() {
                state.set_value(&["rlv2", "current", part], value)?;
            }
        }
    }
    // moveTo 只额外揭示目标列（官方 1719/1725），不点亮下一列。
    {
        let mut map = current
            .get("map")
            .cloned()
            .ok_or_else(|| RuleError::bad_request("当前没有地图"))?;
        recompute_fog(state, &zone_key, &mut map, &[x], Some(&json!({"x":x,"y":y})))?;
        current["map"] = map;
    }
    if theme == "rogue_2" {
        let inventory_before = current["inventory"].clone();
        super::caerula_combat::enter_nonbattle(state, pkg, &detail, &mut current, zone, node_type, now)?;
        if current["inventory"] != inventory_before {
            state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
        }
    }
    // 官方 delta 只带被改动的 current 分区（player/map，锁路时再加 inventory），
    // 逐个路径写回；整块写 current 会让 delta 带出全部 8 个分区。
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    if theme == "rogue_1" {
        super::monthly::visit_node(state, pkg, node_type);
        super::phantom_opening::refresh_mission(state, pkg, &mut player);
    }
    if matches!(key_spend, Some(RouteKeySpend::Consumable)) {
        let cost = detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
        super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "KEY_POINT", cost);
    }
    if theme == "rogue_2" {
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
            super::caerula_modes::progress(pkg, &current, &mut player, "NODE_ENTER", name, 1);
        }
        super::collection::visit_node(state, pkg, now, node_type)?;
    }
    if theme == "rogue_3" {
        super::monthly::visit_node(state, pkg, node_type);
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    let map = current
        .get("map")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有地图"))?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    if let Some(spend) = &key_spend {
        match spend {
            RouteKeySpend::Vision => {
                if let Some(module) = current.get("module").cloned() {
                    state.set_value(&["rlv2", "current", "module"], module)?;
                }
            }
            RouteKeySpend::Consumable => {
                if let Some(inventory) = current.get("inventory").cloned() {
                    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
                }
            }
        }
    }
    if current.get("module") != module_before_move.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    super::sarkaz_challenge::update(state, pkg)?;
    if theme == super::sarkaz_mechanics::THEME {
        for section in ["inventory", "troop"] {
            if state.get(&["rlv2", "current", section]).as_ref() != current.get(section) {
                state.set_value(&["rlv2", "current", section], current[section].clone())?;
            }
        }
    }
    if theme == "rogue_5" {
        if current["map"]["zones"][&zone_key]["type"].as_str() != Some("SP") {
            super::monthly::visit_node(state, pkg, node_type);
        }
        super::training::nonbattle_node(state, &current, zone, &node_index, node_type)?;
        super::jiyuan_progress::update_challenge(state, pkg)?;
    }
    if let Some((buff, inventory)) = phantom_before {
        if current["buff"] != buff {
            state.set_value(&["rlv2", "current", "buff"], current["buff"].clone())?;
        }
        if current["inventory"] != inventory {
            state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
        }
    }
    Ok(())
}

/// 节点 pos 是否等于 (x,y)。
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
        && super::jiyuan_copper::active_buffs(pkg, current).iter().any(|buff| {
            buff.key == "unlock_system" && buff.text("type").as_deref() == Some("MOVE_ADD_VERTICAL_PATH")
        })
}

/// 校验 to 是否从 from 可达；返回该边是否 key 边（新层入口只允许入口列）。
pub(super) fn check_reachable(
    nodes: &Map<String, Value>,
    from: &Value,
    x: i64,
    y: i64,
    entry_x: i64,
    vertical: bool,
) -> Result<bool, RuleError> {
    match from {
        Value::Object(position) => {
            let (Some(cx), Some(cy)) = (
                position.get("x").and_then(Value::as_i64),
                position.get("y").and_then(Value::as_i64),
            ) else {
                return Err(RuleError::bad_request("当前位置无效"));
            };
            if cx == x && cy == y {
                return Err(RuleError::bad_request("已经在该节点"));
            }
            if nodes.values().any(|node| node_position_is(node, x, y) && node.get("fts").is_some()) {
                return Err(RuleError::bad_request("目标节点已经过"));
            }
            let current_node = nodes
                .values()
                .find(|node| node_position_is(node, cx, cy))
                .ok_or_else(|| RuleError::bad_request("当前节点不存在"))?;
            if vertical && cx == x && cy.abs_diff(y) == 1 {
                return Ok(false);
            }
            let next = current_node
                .get("next")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for edge in &next {
                if edge.get("x").and_then(Value::as_i64) == Some(x)
                    && edge.get("y").and_then(Value::as_i64) == Some(y)
                {
                    return Ok(edge.get("key").and_then(Value::as_bool).unwrap_or(false));
                }
            }
            Err(RuleError::bad_request("目标节点不可达"))
        }
        _ => {
            if x != entry_x {
                return Err(RuleError::bad_request("新层入口只能选择第一列节点"));
            }
            Ok(false)
        }
    }
}

pub(super) fn clear_run_context(state: &mut PlayerState) -> Result<(), RuleError> {
    for key in ["truth", "battle", "shopRefresh", "portal", "run"] {
        crate::ext::ext_remove(state, &["rlv2", key])?;
    }
    Ok(())
}

// rogue_3 迷雾与视野

/// 本仓 RoguelikeEventType::UNKNOWN（迷雾节点的公开 type）。
const EV_UNKNOWN: i64 = 256;
/// 迷雾 visibility：HIDE_BATTLE。
pub(super) const HIDE_BATTLE: i64 = 2;
/// 迷雾 visibility：HIDE_INVISIBLE。
const HIDE_INVISIBLE: i64 = 1;

/// dnExt 真相分区：dnExt.rlv2.truth.<zone_key> = {"nodes":{<index>:{type[,stage]}}}。
pub(super) fn truth_zone(state: &mut PlayerState, zone_key: &str) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone_key])
}

pub(super) fn generate_run_zone(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
) -> Result<(Value, Option<Value>), RuleError> {
    generate_run_zone_inner(state, pkg, theme, zone, seed, false)
}

pub(super) fn return_to_castle_floor(
    state: &mut PlayerState,
    pkg: &Package,
    zone: i64,
    seed: u64,
) -> Result<(Value, Option<Value>), RuleError> {
    generate_run_zone_inner(state, pkg, "rogue_1", zone, seed, true)
}

fn generate_run_zone_inner(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
    returning: bool,
) -> Result<(Value, Option<Value>), RuleError> {
    let config = crate::ext::ext_get(state, &["rlv2", "run", "mapConfigV1"])
        .as_ref()
        .map(|snapshot| crate::rlv2::map::RunMapConfig::from_snapshot(theme, snapshot))
        .transpose()?;
    let pool_config = crate::ext::ext_get(state, &["rlv2", "run", "poolConfigV1"])
        .as_ref()
        .map(|snapshot| RunPoolConfig::from_snapshot(theme, snapshot))
        .transpose()?;
    let investigation = (theme == super::sami_story::THEME)
        .then(|| state.get(&["rlv2", "current"]))
        .flatten();
    if let Some(id) = investigation.as_ref().and_then(super::sami_modes::investigation) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)
            .ok_or_else(|| RuleError::internal("萨米主题配置缺失"))?;
        return crate::rlv2::map::generate_investigation(
            &detail, id, zone, seed, config.as_ref(), pool_config.as_ref(),
        );
    }
    let rogue5_options = if theme == "rogue_5" {
        super::jiyuan_mechanics::floor_options(state)
    } else {
        Default::default()
    };
    let castle = if theme == "rogue_1" {
        Some(state.get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("古堡对局状态缺失"))?)
    } else {
        None
    };
    let (mut generated, mut truth) = if let Some(current) = castle.as_ref() {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)
            .ok_or_else(|| RuleError::internal("古堡内容包缺失"))?;
        let grade = current.pointer("/game/equivalentGrade").and_then(Value::as_i64).unwrap_or(0);
        let predefined = current.pointer("/game/predefined").and_then(Value::as_str);
        let generated = crate::rlv2::map::generate_castle_zone(
            &detail, zone, seed, config.as_ref(), grade, predefined, returning,
        )?;
        (generated, None)
    } else if theme == "rogue_2" && zone > 1 {
        let current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("水月对局状态缺失"))?;
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme).ok_or_else(|| RuleError::internal("水月主题配置缺失"))?;
        let variations = super::caerula_combat::floor_variations(&detail, &current, zone, seed);
        (crate::rlv2::map::generate_rogue2_run_zone(&detail, zone, seed, config.as_ref(), variations), None)
    } else {
        crate::rlv2::map::generate_zone(pkg, theme, zone, seed, config.as_ref(), rogue5_options)?
    };
    if let Some(pool_config) = pool_config.as_ref() {
        if let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) {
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
    if let Some(current) = castle.as_ref() {
        super::phantom_endings::set_floor_boss(current, &mut generated, zone);
        truth = crate::rlv2::map::mask_castle_zone(&mut generated, zone);
    }
    Ok((generated, truth))
}

/// 读一个节点的 shadow 真实 type/stage（旧存档无 truth 返回 None）。
pub(super) fn truth_node(
    state: &mut PlayerState,
    zone_key: &str,
    node_index: &str,
) -> Option<(i64, Option<String>)> {
    let zone = truth_zone(state, zone_key)?;
    let node = zone.get("nodes")?.get(node_index)?;
    let ty = node.get("type").and_then(Value::as_i64)?;
    let stage = node
        .get("stage")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some((ty, stage))
}

/// module.vision.value（module 是 current.module；非 rogue_3 / 旧档缺省 0）。
pub(super) fn vision_value(module: &Value) -> i64 {
    module
        .get("vision")
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// current.module.vision.value。
fn current_vision(current: &Value) -> i64 {
    current.get("module").map(vision_value).unwrap_or(0)
}

/// 内容包 modules.<theme>.vision.moduleConsts.MaxVision。
pub(super) fn vision_max(pkg: &Package, theme: &str) -> Option<i64> {
    let module = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)?;
    let vision = module.table("Vision")?;
    vision.table("ModuleConsts")?.i64("MaxVision")
}

pub(super) fn set_vision_value(module: &mut Value, value: i64, max: Option<i64>) {
    let Some(vision) = module.get_mut("vision").and_then(Value::as_object_mut) else {
        return;
    };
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

/// 节点 pos.x。
pub(super) fn node_pos_x(node: &Value) -> Option<i64> {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
}

/// 层内已访问列：列内任一节点 fts>0（官方已访问列不回退）。
fn visited_columns(nodes: &Map<String, Value>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for node in nodes.values() {
        if node.get("fts").and_then(Value::as_i64).unwrap_or(0) > 0 {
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
    let Some(nodes) = truth.get("nodes").and_then(Value::as_object) else {
        return out;
    };
    for (index, node) in nodes {
        let ty = node.get("type").and_then(Value::as_i64).unwrap_or(0);
        if ty & 0b100 == 0 {
            continue;
        }
        let Some(x) = index.parse::<i64>().ok().map(|value| value / 100) else {
            continue;
        };
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// 按「可见列集合」重算一层迷雾（可见性可回退：官方 1701→1703）。
///
/// - visible_columns：本次动作保证可见的列；
/// - 已访问列（fts>0）与 BOSS 列恒可见；
/// - 可见节点恢复 shadow 真实 type + visibility=0，BOSS 补 stage，其余节点保留已分配 stage；
/// - 不可见节点重写 type=256 + visibility(战斗 2 / 非战斗 1) 并清 stage；
/// - 无 truth（非 rogue_3 / 旧存档）时 no-op。返回地图是否变化。
pub(super) fn recompute_fog(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    visible_columns: &[i64],
    cursor: Option<&Value>,
) -> Result<bool, RuleError> {
    let is_portal_zone = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("zone_s_"));
    let Some(truth) = truth_zone(state, zone_key) else {
        return Ok(false);
    };
    if current_theme(state).as_deref() == Some("rogue_1") {
        let Some(zone) = map.get_mut("zones").and_then(|zones| zones.get_mut(zone_key)) else {
            return Ok(false);
        };
        let position = zone["nodes"].as_object().into_iter().flat_map(Map::values)
            .filter(|node| node.get("fts").is_some())
            .max_by_key(|node| (node["fts"].as_i64().unwrap_or(0), node_pos_x(node)))
            .and_then(|node| node.get("pos")).cloned();
        return Ok(crate::rlv2::map::refresh_castle_fog(zone, &truth, position.as_ref()));
    }
    let truth_nodes = truth
        .get("nodes")
        .and_then(Value::as_object)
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
        let Some(x) = node_pos_x(node) else {
            continue;
        };
        let has_visibility = node.get("visibility").is_some();
        let truth_node = truth_nodes.get(index);
        let real_ty = truth_node
            .and_then(|value| value.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or_else(|| node.get("type").and_then(Value::as_i64).unwrap_or(0));
        let visible = visible_columns.contains(&x) || visited.contains(&x) || boss.contains(&x)
            || truth_node.and_then(|node| node["totemVisible"].as_bool()).unwrap_or(false);
        if visible {
            node["type"] = json!(real_ty);
            if has_visibility {
                node["visibility"] = json!(if !visited.contains(&x)
                    && super::sami_totem::has_effect(node, "node_effect_B_E1_a") { 3 } else { 0 });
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

/// 进层初始揭示：入口列起 max(1, vision-1) 列（vision3→2 列、vision2→1 列）。
fn reveal_entry_layer(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    vision: i64,
) -> Result<bool, RuleError> {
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

/// 按 current 里 cursor 的位置刷新迷雾（chooseBattleReward/selectChoice 结算后）。
pub(super) fn refresh_cursor_fog(
    state: &mut PlayerState,
    current: &mut Value,
) -> Result<(), RuleError> {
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
    if current["game"]["theme"].as_str() == Some(super::sami_story::THEME)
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
    let Some(mut map) = current.get("map").cloned() else {
        return Ok(());
    };
    let vision = current_vision(current);
    let visible: Vec<i64> = (cx..cx + vision.max(1)).collect();
    recompute_fog(
        state, &zone.to_string(), &mut map, &visible, current.pointer("/player/cursor/position"),
    )?;
    current["map"] = map;
    Ok(())
}

/// 锁路扣费结果。
pub(super) enum RouteKeySpend {
    /// 扣的是抗干扰指数（module.vision，已在 spend_route_key 内写回）。
    Vision,
    /// 扣的是 inventory.consumable 里的普通道具。
    Consumable,
}

/// 扣锁路费用（官方 gameConst.UnlockRouteItemId × UnlockRouteItemCount）。
///
/// rogue_3 的 key 物品是 VISION 资源本身（module.vision），其它主题仍走背包消耗品；
/// 未配置 key 物品时返回 None。
pub(super) fn spend_route_key(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
) -> Result<Option<RouteKeySpend>, RuleError> {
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
        let Some(module) = current.get("module") else {
            return Ok(None);
        };
        let have = vision_value(module);
        if have < count {
            return Err(RuleError::bad_request("钥匙不足，无法开启该路线"));
        }
        super::sami_chaos::change_vision(current, pkg, -count);
        return Ok(Some(RouteKeySpend::Vision));
    }
    if theme == super::sarkaz_mechanics::THEME && item_id == super::sarkaz_mechanics::IDEA {
        super::sarkaz_mechanics::consume_item(current, &item_id, count)?;
        return Ok(Some(RouteKeySpend::Vision));
    }
    let have = current
        .get("inventory")
        .and_then(|inventory| inventory.get("consumable"))
        .and_then(|consumable| consumable.get(&item_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if have < count {
        return Err(RuleError::bad_request("钥匙不足，无法开启该路线"));
    }
    consumable_add(current, &item_id, -count);
    Ok(Some(RouteKeySpend::Consumable))
}
