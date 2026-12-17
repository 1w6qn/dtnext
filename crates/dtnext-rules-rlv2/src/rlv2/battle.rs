use super::exploration::{
    check_reachable, node_pos_x, recompute_fog, spend_route_key, truth_node, RouteKeySpend,
    HIDE_BATTLE,
};
use super::*;
use super::content::stage_pool;

// BoxProb 是按位置排列的 double 数组，箱型分布未公开，沿用 9:3:1 的估算。
pub(super) fn roll_chests(
    detail: &Record<'_>, stage: &str, rng: &mut SeededRng, boost: f64, guaranteed: Option<usize>,
) -> Value {
    let Some(constants) = detail.table("GameConst") else { return json!({}) };
    let slots = scrap::row(detail, "Stages", stage).and_then(|row| row.list("BoxProb"));
    let count = guaranteed.unwrap_or_else(|| slots.as_ref().map_or(0, |slots| {
        (0..slots.len()).filter(|&i| slots.f64(i).is_some_and(|p| rng_chance(rng, (p * boost).min(1.0)))).count()
    }));
    let mut boxes = Map::new();
    for _ in 0..count {
        let field = match rng_below(rng, 13) {
            0..=8 => "NormBoxTrapId",
            9..=11 => "RareBoxTrapId",
            _ => "BadBoxTrapId",
        };
        if let Some(id) = constants.str(field) {
            let amount = boxes.get(id).and_then(Value::as_i64).unwrap_or(0);
            boxes.insert(id.into(), json!(amount + 1));
        }
    }
    Value::Object(boxes)
}

pub(super) fn chest_count(boxes: &Value) -> i64 {
    boxes.as_object().into_iter().flat_map(Map::values).filter_map(Value::as_i64).sum()
}

/// 一场战斗的权威结果：battleFinish 请求里的 data（AES 战报）解密后得到。
#[derive(Debug, Clone)]
pub struct BattleOutcome {
    pub complete_state: i64,
    pub kill_cnt: i64,
    pub leaked_enemies: i64,
    pub interrupt: bool,
    pub give_up: bool,
    pub deployments: std::collections::BTreeMap<String, i64>,
    pub skill_triggers: std::collections::BTreeMap<String, i64>,
    pub enemy_kills: std::collections::BTreeMap<String, i64>,
    pub radian_kill_event: i64,
    pub jiyuan: super::jiyuan_mechanics::JiyuanBattleFacts,
    pub blackstream_dog_exits: i64,
    pub blackstream_trader_escaped: bool,
    pub blackstream_ending_facts: super::blackstream_story::ExplorerBattleFacts,
    pub blackstream_artifact_kills: i64,
    pub blackstream_hp_left: Option<i64>,
    pub phantom: super::phantom_battle::PhantomBattleFacts,
    pub sky_snapshot: Option<super::portal::sky_battle::SkyBattleSnapshot>,
    pub sky_counts: Option<[i32; 2]>,
    pub sarkaz: super::sarkaz_relics::BattleFacts,
    pub caerula_knight_lost: bool,
    pub caerula_healing: i64,
    pub caerula_drifter_escapes: i64,
    pub caerula_endbook_facts: u8,
    pub caerula_relic_kills: i64,
    pub sami_box_gold: i64,
}

impl BattleOutcome {
    pub(super) fn perfect(&self) -> bool {
        self.complete_state == 3
    }

    pub(super) fn perfect_after_damage(&self, (shield_loss, hp_loss): (i64, i64)) -> bool {
        hp_loss == 0 && (self.perfect() || shield_loss > 0)
    }

    pub(super) fn victory(&self) -> bool {
        self.complete_state >= 2
    }
}

/// 战斗结算后的走向（供 shard 记录日志/审计）。
#[derive(Debug, Clone)]
pub struct BattleFinishOutcome {
    pub victory: bool,
    pub final_battle: bool,
    pub push_messages: Vec<Value>,
}

/// 内容包 PlayerLevelTable 的一行（达到该级所需经验与该级效果）。
pub(super) struct LevelRow {
    pub(super) level: i64,
    pub(super) exp: i64,
    pub(super) population_up: i64,
    pub(super) squad_capacity_up: i64,
    pub(super) max_hp_up: i64,
}

/// 移动到目标节点并开战。
///
/// 官方口径（docs/research/rlv2-combat-loop.md §2.1）：
/// - to 是权威输入：按坐标找当前层节点，取节点 stage 为实际关卡；
/// - 响应顶层额外回 battleId，目标节点补 fts=now；
/// - cursor=to、trace 追加一条、state=PENDING，pending 前插 BATTLE；
/// - 关卡以地图赋值为准；界园额外校验剧情暂离的干员不可编入战斗。
pub fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
    squad: &Value,
) -> Result<String, RuleError> {
    match current_theme(state).as_deref() {
        Some("rogue_6") => return Err(RuleError::bad_request("黑流树海必须使用网格移动开战")),
        Some("rogue_2") => super::caerula_events::validate_squad(state, squad)?,
        Some("rogue_5") => super::jiyuan_mechanics::validate_squad(state, squad)?,
        _ => {}
    }
    let mut candidate = state.fork();
    let id = start_battle_at_node(&mut candidate, pkg, now, to)?;
    super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
    super::caerula_modes::record_squad(&mut candidate, squad)?;
    super::caerula_progress::record_squad(&mut candidate, squad)?;
    record_battle_squad(&mut candidate, squad)?;
    super::jiyuan_progress::update_challenge(&mut candidate, pkg)?;
    super::caerula_commission::record_lineup(&mut candidate, pkg, squad)?;
    *state = candidate;
    Ok(id)
}

pub(super) fn record_battle_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let troop = state.get(&["rlv2", "current", "troop", "chars"]).unwrap_or_default();
    let members: Vec<_> = squad["slots"].as_array().into_iter().flatten().filter_map(|slot| {
        let inst = &slot["charInstId"];
        let id = inst.as_i64().or_else(|| inst.as_str()?.parse().ok())?;
        let char = troop.get(id.to_string())?;
        let mut member = json!({
            "charId": char["charId"].as_str()?,
            "phase": char["upgradePhase"].as_i64().unwrap_or(0),
        });
        if let Some(form) = char["currentTmpl"].as_str().filter(|s| !s.is_empty()) {
            member["currentTmpl"] = json!(form);
        }
        Some(member)
    }).collect();
    crate::ext::ext_set(state, &["rlv2", "battle", "squadChars"], Value::Array(members))?;
    Ok(())
}

pub(super) fn start_battle_at_node(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
) -> Result<String, RuleError> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let mut player = common::require_player(state)?;
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        return Err(RuleError::bad_request("当前不处于可移动状态"));
    }
    let pending = common::pending_slice(&player);
    if !pending.is_empty() {
        return Err(RuleError::bad_request("当前还有未处理的事件"));
    }
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if zone <= 0 {
        return Err(RuleError::bad_request("当前不在地图层"));
    }
    let (Some(x), Some(y)) = (
        to.get("x").and_then(Value::as_i64),
        to.get("y").and_then(Value::as_i64),
    ) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let Some(mut map) = state.get(&["rlv2", "current", "map"]) else {
        return Err(RuleError::bad_request("当前没有地图"));
    };
    let zone_key = zone.to_string();
    let node_index = {
        let nodes = map
            .get("zones")
            .and_then(|zones| zones.get(&zone_key))
            .and_then(|z| z.get("nodes"))
            .and_then(Value::as_object)
            .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
        nodes
            .iter()
            .find(|(_, node)| {
                node.get("pos")
                    .and_then(|pos| pos.get("x"))
                    .and_then(Value::as_i64)
                    == Some(x)
                    && node
                        .get("pos")
                        .and_then(|pos| pos.get("y"))
                        .and_then(Value::as_i64)
                        == Some(y)
            })
            .map(|(index, _)| index.clone())
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?
    };
    let (public_type, public_stage, visibility) = {
        let node = map
            .get("zones")
            .and_then(|zones| zones.get(&zone_key))
            .and_then(|z| z.get("nodes"))
            .and_then(|nodes| nodes.get(&node_index))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
        (
            node.get("type").and_then(Value::as_i64).unwrap_or(0),
            node.get("stage")
                .and_then(Value::as_str)
                .map(str::to_string),
            node.get("visibility").and_then(Value::as_i64),
        )
    };
    // 迷雾节点（type=256）以服务端私有 shadow 的真实类型/关卡为准，不信任公开字段。
    let truth = truth_node(state, &zone_key, &node_index);
    let (node_type, truth_stage) = match &truth {
        Some((ty, stage)) => (*ty, stage.clone()),
        None => (public_type, None),
    };
    // 战斗节点：官方事件位标志 BATTLE_NORMAL=1 / BATTLE_ELITE=2 / BATTLE_BOSS=4。
    let is_battle = node_type & 0b111 != 0
        || public_type & 0b111 != 0
        || (!matches!(theme.as_str(), "rogue_4" | "rogue_5")
            && (node_type == 262_144 || public_type == 262_144))
        || (theme == "rogue_6" && (node_type == 134_217_728 || public_type == 134_217_728))
        || visibility == Some(HIDE_BATTLE);
    if !is_battle {
        return Err(RuleError::bad_request("目标节点不是战斗节点"));
    }
    let detail = common::theme_detail(pkg, &theme)?;
    let stage_zone = if map
        .pointer(&format!("/zones/{zone_key}/type"))
        .and_then(Value::as_str)
        == Some("SP")
    {
        super::portal::sky_origin_zone(state)
            .or_else(|| {
                crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone_key])
                    .and_then(|origin| origin.get("returnZone").and_then(Value::as_i64))
            })
            .unwrap_or(zone)
    } else {
        zone
    };
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let story_stage = if theme == "rogue_2" && node_type == 4 && (5..=6).contains(&zone) {
        Some(super::caerula_story::boss_stage(&current, zone)
            .ok_or_else(|| RuleError::bad_request("尚未解锁该层结局关卡"))?.to_owned())
    } else {
        None
    };
    let stage_id = match story_stage.or(public_stage).or(truth_stage) {
        Some(stage) => stage,
        None => {
            let ty = if node_type & 0b111 != 0 {
                node_type
            } else {
                public_type
            };
            if ty & 0b111 == 0 {
                return Err(RuleError::bad_request("迷雾节点缺少关卡信息，请先进入该层"));
            }
            pick_battle_stage(
                &detail,
                &theme,
                stage_zone,
                x,
                y,
                ty,
                now,
                pool_config.as_ref(),
            )?
        }
    };
    // 邻接校验与锁路扣费（1703：key 边扣 vision，不扣 consumable）。
    let from = player
        .get("cursor")
        .and_then(|cursor| cursor.get("position"))
        .cloned()
        .unwrap_or(Value::Null);
    let nodes_ref = map
        .get("zones")
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|z| z.get("nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
    let entry_x = nodes_ref.values().filter_map(node_pos_x).min().unwrap_or(0);
    let sky_zone = super::portal::is_sky_zone(&current, zone);
    let key_edge = !sky_zone && check_reachable(
        nodes_ref, &from, x, y, entry_x, super::exploration::copper_vertical(pkg, &current),
    )?;
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::check_move(&current)?;
        if current["troop"]["hasExpeditionReturn"].as_bool() == Some(true) {
            return Err(RuleError::bad_request("请先确认派遣干员归队"));
        }
    }
    let key_spend = if key_edge {
        spend_route_key(pkg, &theme, &detail, &mut current)?
    } else {
        None
    };
    let module_before_sky_move = current.get("module").cloned();
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::move_cost(&mut current);
        player["property"] = current["player"]["property"].clone();
        if key_spend.is_some() {
            run_counter_add(state, &["sarkaz", "openRoad"], 1);
        }
    }
    super::portal::visit_sky(state, &mut current, zone, &node_index, true)?;
    if let Some(spend) = &key_spend {
        match spend {
            RouteKeySpend::Vision => {
                if let Some(module) = current.get("module").cloned() {
                    state.set_value(&["rlv2", "current", "module"], module)?;
                }
            }
            RouteKeySpend::Consumable => {
                let cost = detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
                super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "KEY_POINT", cost);
                if let Some(inventory) = current.get("inventory").cloned() {
                    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
                }
            }
        }
    }
    {
        let node = map
            .get_mut("zones")
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|z| z.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(&node_index))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
        node["stage"] = json!(stage_id);
        node["fts"] = json!(now);
        if node.get("visibility").is_some() {
            node["visibility"] = json!(0);
        }
        if node_type & 0b111 != 0 || node_type == 262_144 {
            node["type"] = json!(node_type);
        }
    }
    // moveAndBattleStart 揭示目标列与紧邻的下一列（官方 1675/1689/1703）。
    recompute_fog(state, &zone_key, &mut map, &[x, x + 1], Some(&json!({"x":x,"y":y})))?;
    let event_index = next_event_index(state)?;
    let sky_battle = sky_zone && stage_id.starts_with("ro5_sv_");
    let battle_id = if sky_battle {
        battle_id_for(now, &format!("{theme}|{event_index}"), zone, x, y)
    } else {
        battle_id_for(now, &theme, zone, x, y)
    };
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_relics::node_rewards(
            state, pkg, &detail, &mut current, &mut player, node_type, now, event_index,
        )?;
        super::sarkaz_challenge::after_node(state, pkg, &mut current, &mut player, node_type, now)?;
    }
    let sanity = state
        .get(&["rlv2", "current", "module", "san", "sanity"])
        .and_then(|value| value.as_i64())
        .unwrap_or(100);
    let mut trace = player
        .get("trace")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let to = json!({ "x": x, "y": y });
    trace.push(json!({ "zone": zone, "position": to }));
    player["state"] = json!("PENDING");
    player["cursor"] = json!({ "zone": zone, "position": to });
    player["trace"] = Value::Array(trace);
    if theme == "rogue_5" && !sky_zone {
        super::monthly::visit_node(state, pkg, node_type);
    }
    let mut runes = super::training_effects::battle_runes(state, pkg, &theme, zone);
    if theme == "rogue_5" {
        runes.extend(super::jiyuan_combat::battle_runes(pkg, &current, &stage_id, zone));
        if super::jiyuan_combat::update_copper_owned(pkg, &mut current) {
            state.set_value(&["rlv2", "current", "inventory", "relic"], current["inventory"]["relic"].clone())?;
        }
    }
    if theme == "rogue_1" {
        runes.extend(super::development::phantom_battle_runes(state, pkg));
    }
    if theme == super::sarkaz_mechanics::THEME {
        runes.extend(super::sarkaz_mechanics::development_runes(state, pkg));
        runes.extend(super::sarkaz_era::battle_runes(&current));
        runes.extend(super::sarkaz_challenge::battle_runes(&current, zone));
    }
    if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
        super::caerula_modes::progress(pkg, &current, &mut player, "NODE_ENTER", name, 1);
    }
    let (dice_roll, boxes) = if theme == "rogue_2" {
        super::caerula_commission::enter(&mut player, node_type, key_edge);
        super::caerula_commission::runes(&player, &mut runes);
        super::caerula_combat::variation_runes(&current, zone, &mut runes);
        super::caerula_combat::start_values(pkg, &detail, &current, &mut player, &stage_id, zone, now, event_index)
    } else if theme == "rogue_3" {
        (json!([1]), super::sami_chaos::battle_boxes(&detail, &current, &stage_id, &battle_id))
    } else { (json!([1]), json!({})) };
    if matches!(theme.as_str(), "rogue_3")
        && current["map"]["zones"][&zone_key]["type"].as_str() != Some("SP")
    {
        super::monthly::visit_node(state, pkg, node_type);
    }
    let mut sami_temp_chars = Vec::new();
    if theme == "rogue_3" {
        super::sami_chaos::node_rewards(state, pkg, &detail, &mut current, node_type, x, now, event_index)?;
        player["property"] = current["player"]["property"].clone();
        runes.extend(super::sami_chaos::battle_runes(pkg, &current, zone));
        runes.extend(super::sami_progress::battle_runes(state, pkg, &current));
        if let Some(node) = super::sami_chaos::battle_node(state, &map, &zone_key, &node_index) {
            runes.extend(super::sami_totem::battle_runes(pkg, &current, &node));
            sami_temp_chars = super::sami_totem::battle_temp_chars(pkg, &current, &node, now);
        }
    }
    player["pending"] = json!([{
        "index": format!("e_{event_index}"),
        "type": "BATTLE",
        "content": { "battle": {
            "state": 1,
            "chestCnt": 0,
            "goldTrapCnt": 0,
            "diceRoll": dice_roll,
            "boxInfo": boxes,
            "tmpChar": sami_temp_chars,
            "sanity": sanity,
            "unKeepBuff": runes,
        } }
    }]);
    if theme == "rogue_3" && super::sami_modes::investigation(&current).is_some() {
        let battle = &mut player["pending"][0]["content"]["battle"];
        battle["isFailProtect"] = json!(super::sami_modes::retreat_cost(pkg, &current, node_type).is_some());
        if super::sami_modes::investigation(&current) == Some(3) {
            battle["chestCnt"] = json!(chest_count(&boxes));
        }
    }
    if theme == "rogue_5" {
        let battle = &mut player["pending"][0]["content"]["battle"];
        if sky_battle {
            super::portal::sky_battle::prepare(state, &zone_key, &node_index, &stage_id, now, battle)?;
        } else {
            battle["enemyHpInfo"] = super::jiyuan_mechanics::enemy_hp_info(state);
        }
    }
    if theme == "rogue_1" {
        super::monthly::visit_node(state, pkg, node_type);
        super::phantom_battle::move_resources(state, pkg, &current, &mut player, zone, true)?;
        let mut battle = player["pending"][0]["content"]["battle"].take();
        super::phantom_battle::start(
            pkg, &mut current, &mut player, &detail, &stage_id, &battle_id, &mut battle, now,
        );
        player["pending"][0]["content"]["battle"] = battle;
        state.set_value(&["rlv2", "current", "buff", "capsule"], current["buff"]["capsule"].take())?;
    }
    if theme == super::sarkaz_mechanics::THEME {
        let boxes = super::sarkaz_relics::battle_boxes(pkg, &detail, &current, &stage_id, seed(now, &theme, &battle_id));
        let battle = &mut player["pending"][0]["content"]["battle"];
        if super::sarkaz_challenge::id(&current) == Some(12) {
            battle["chestCnt"] = json!(chest_count(&boxes));
        }
        battle["boxInfo"] = boxes;
        battle["isFailProtect"] = json!(super::sarkaz_rescue::protection(
            pkg, &detail, &current, zone, &map["zones"][&zone_key]["nodes"][&node_index], &stage_id,
        ).is_some());
        super::sarkaz_refresh::project(state, pkg, &current, &mut map["zones"][&zone_key]);
        for section in ["inventory", "troop"] {
            if state.get(&["rlv2", "current", section]).as_ref() != current.get(section) {
                state.set_value(&["rlv2", "current", section], current[section].clone())?;
            }
        }
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    if current.get("module") != module_before_sky_move.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId": battle_id,
            "stage": stage_id,
            "zone": zone,
            "position": { "x": x, "y": y },
            "node": node_index,
            "ts": now,
        }),
    )?;
    super::collection::visit_node(state, pkg, now, node_type)?;
    Ok(battle_id)
}

/// 启动当前节点排队的战斗，不移动地图游标。
pub fn start_queued_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
) -> Result<String, RuleError> {
    let mut candidate = state.fork();
    match current_theme(&mut candidate).as_deref() {
        Some("rogue_2") => super::caerula_events::validate_squad(&mut candidate, squad)?,
        Some("rogue_5") => super::jiyuan_mechanics::validate_squad(&mut candidate, squad)?,
        _ => {}
    }
    let id = start_queued_battle_inner(&mut candidate, pkg, now, stage_id, squad)?;
    super::caerula_commission::record_lineup(&mut candidate, pkg, squad)?;
    super::caerula_modes::record_squad(&mut candidate, squad)?;
    super::caerula_progress::record_squad(&mut candidate, squad)?;
    record_battle_squad(&mut candidate, squad)?;
    *state = candidate;
    Ok(id)
}

fn start_queued_battle_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
) -> Result<String, RuleError> {
    let theme = common::require_theme(state)?;
    if theme == "rogue_6" && super::blackstream_mechanics::hunt_waiting(state) {
        let battle_id = super::blackstream_mechanics::start_hunt(state, now, stage_id, None)?;
        super::mercenary::record_squad(state, squad)?;
        super::blackstream_battle::prepare(state, pkg, squad)?;
        return Ok(battle_id);
    }
    let mut player = common::require_player(state)?;
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Err(RuleError::bad_request("当前没有待启动的战斗事件"));
    }
    let mut pending = common::pending_events(&player);
    let Some(event_index) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE"))
    else {
        return Err(RuleError::bad_request("当前没有待启动的战斗事件"));
    };
    if event_index != 0 {
        return Err(RuleError::bad_request("当前还有未处理的事件"));
    }
    let battle = pending[event_index]
        .get("content")
        .and_then(|content| content.get("battle"))
        .ok_or_else(|| RuleError::bad_request("战斗事件数据无效"))?;
    if battle.get("state").and_then(Value::as_i64) != Some(0) {
        return Err(RuleError::bad_request("当前战斗事件已启动"));
    }

    let cursor = player
        .get("cursor")
        .ok_or_else(|| RuleError::bad_request("当前游标不存在"))?;
    let zone = cursor
        .get("zone")
        .and_then(Value::as_i64)
        .filter(|zone| *zone > 0)
        .ok_or_else(|| RuleError::bad_request("当前不在地图层"))?;
    let position = cursor
        .get("position")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前游标位置无效"))?;
    let (Some(x), Some(y)) = (
        position.get("x").and_then(Value::as_i64),
        position.get("y").and_then(Value::as_i64),
    ) else {
        return Err(RuleError::bad_request("当前游标位置无效"));
    };
    let story_battle = theme == "rogue_6"
        && super::blackstream_story::battle_event(state).as_deref()
            == pending[event_index].get("index").and_then(Value::as_str)
        && pending[event_index]
            .get("index")
            .and_then(Value::as_str)
            .is_some();
    let hunt_mark = story_battle
        && crate::ext::ext_get(state, super::blackstream_relics::HUNT_MARK_EVENT)
        .is_some_and(|index| index.as_str() == pending[event_index]["index"].as_str());
    let mut map = state
        .get(&["rlv2", "current", "map"])
        .ok_or_else(|| RuleError::bad_request("当前没有地图"))?;
    let zone_key = zone.to_string();
    let nodes = map
        .get("zones")
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
    let (node_index, node_stage) = nodes
        .iter()
        .find(|(_, node)| {
            node.get("pos")
                .and_then(|pos| pos.get("x"))
                .and_then(Value::as_i64)
                == Some(x)
                && node
                    .get("pos")
                    .and_then(|pos| pos.get("y"))
                    .and_then(Value::as_i64)
                    == Some(y)
                && (story_battle
                    || (theme == super::sami_story::THEME
                        && node["stage"].as_str().is_some_and(|stage| {
                            matches!(stage, "ro3_ev_8" | "ro3_ev_9")
                                || node["type"].as_i64() == Some(EV_SACRIFICE) && stage.starts_with("ro3_e_")
                        }))
                    || (theme == "rogue_5"
                        && super::jiyuan_mechanics::queued_stage(node["stage"].as_str().unwrap_or_default()))
                    || node["type"].as_i64() == Some(32)
                    || (matches!(node["type"].as_i64(), Some(EV_BATTLE_SHOP | EV_SHOP))
                        && node["stage"].as_str().is_some_and(|stage| {
                            super::map::shop_stages(&theme).is_some_and(|stages| stages.contains(&stage))
                        }))
                    || (theme == super::sarkaz_mechanics::THEME
                        && node["stage"] == super::sarkaz_rescue::TERMINAL_STAGE)
                    || (matches!(theme.as_str(), "rogue_4" | "rogue_6")
                        && node["type"].as_i64() == Some(262_144)))
        })
        .map(|(index, node)| {
            (
                index.clone(),
                node.get("stage")
                    .and_then(Value::as_str)
                    .filter(|stage| !stage.is_empty())
                    .map(str::to_string),
            )
        })
        .ok_or_else(|| RuleError::bad_request("当前游标不在待战节点"))?;
    let stage_missing = node_stage.is_none();
    let stage = match (node_stage, stage_id.is_empty()) {
        (Some(stage), false) if stage != stage_id => {
            return Err(RuleError::bad_request("当前遭遇节点关卡与请求不匹配"));
        }
        (Some(stage), _) => stage,
        (None, false) => stage_id.to_string(),
        (None, true) => return Err(RuleError::bad_request("当前遭遇节点缺少关卡信息")),
    };
    let detail = pkg
        .record(super::RLV2_TABLE, super::RLV2_DETAILS, &theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
    let stage_exists = detail.list("Stages").is_some_and(|stages| {
        (0..stages.len()).any(|index| {
            stages.table(index).and_then(|entry| entry.str("Key")) == Some(stage.as_str())
        })
    });
    if !stage_exists {
        return Err(RuleError::bad_request("当前遭遇战关卡不属于该主题"));
    }

    if stage_missing {
        if let Some(node) = map
            .get_mut("zones")
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|zone| zone.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(&node_index))
        {
            node["stage"] = json!(stage);
        }
    }

    if story_battle && stage_missing {
        return Err(RuleError::internal("命运节点缺少已选关卡"));
    }
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    let battle = pending[event_index]
        .get_mut("content")
        .and_then(|content| content.get_mut("battle"))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("战斗事件数据无效"))?;
    battle.insert("state".to_string(), json!(1));
    if theme == "rogue_2" {
        let mut current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        if super::caerula_combat::update_battle_layers(pkg, &mut current, None) {
            state.set_value(&["rlv2", "current", "inventory", "relic"], current["inventory"]["relic"].clone())?;
        }
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme).ok_or_else(|| RuleError::internal("水月主题配置缺失"))?;
        let (dice, boxes) = super::caerula_combat::start_values(pkg, &detail, &current, &mut player, &stage, zone, now, 0);
        let mut runes = super::training_effects::battle_runes(state, pkg, &theme, zone);
        super::caerula_commission::runes(&player, &mut runes);
        super::caerula_combat::variation_runes(&current, zone, &mut runes);
        battle.insert("diceRoll".into(), dice);
        battle.insert("boxInfo".into(), boxes);
        battle.insert("sanity".into(), json!(super::caerula_combat::light(&current)));
        battle.insert("unKeepBuff".into(), json!(runes));
    }
    if theme == "rogue_5" {
        battle.insert("enemyHpInfo".into(), super::jiyuan_mechanics::enemy_hp_info(state));
        let mut runes = super::training_effects::battle_runes(state, pkg, &theme, zone);
        if let Some(mut current) = state.get(&["rlv2", "current"]) {
            runes.extend(super::jiyuan_combat::battle_runes(pkg, &current, &stage, zone));
            if super::jiyuan_combat::update_copper_owned(pkg, &mut current) {
                state.set_value(&["rlv2", "current", "inventory", "relic"], current["inventory"]["relic"].clone())?;
            }
        }
        battle.insert("unKeepBuff".into(), json!(runes));
    }
    if theme == super::sarkaz_mechanics::THEME {
        let mut runes = super::sarkaz_mechanics::development_runes(state, pkg);
        if let Some(current) = state.get(&["rlv2", "current"]) {
            runes.extend(super::sarkaz_era::battle_runes(&current));
            runes.extend(super::sarkaz_challenge::battle_runes(&current, zone));
            let boxes = super::sarkaz_relics::battle_boxes(pkg, &detail, &current, &stage, seed(now, &theme, &battle_id));
            if super::sarkaz_challenge::id(&current) == Some(12) {
                battle.insert("chestCnt".into(), json!(chest_count(&boxes)));
            }
            battle.insert("boxInfo".into(), boxes);
            let protect = super::sarkaz_rescue::protection(
                pkg, &detail, &current, zone, &map["zones"][&zone_key]["nodes"][&node_index], &stage,
            ).is_some();
            battle.insert("isFailProtect".into(), json!(protect));
        }
        battle.insert("unKeepBuff".into(), json!(runes));
    }
    if (theme == "rogue_6" && stage.starts_with("ro6_duel_"))
        || (theme == super::sarkaz_mechanics::THEME
            && map["zones"][&zone_key]["nodes"][&node_index]["type"].as_i64() == Some(262_144))
        || (theme == "rogue_5" && (super::jiyuan_mechanics::trial(&stage) || super::jiyuan_mechanics::duel(&stage)))
    {
        battle.insert("isFailProtect".into(), json!(true));
    }
    for (key, value) in [
        ("chestCnt", json!(0)),
        ("goldTrapCnt", json!(0)),
        ("diceRoll", json!([])),
        ("boxInfo", json!({})),
        ("tmpChar", json!([])),
        ("sanity", json!(0)),
        (
            "unKeepBuff",
            json!(super::training_effects::battle_runes(
                state, pkg, &theme, zone
            )),
        ),
    ] {
        battle.entry(key.to_string()).or_insert(value);
    }
    if theme == "rogue_3" {
        let current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        let boxes = super::sami_chaos::battle_boxes(&detail, &current, &stage, &battle_id);
        if let Some(id) = super::sami_modes::investigation(&current) {
            let kind = map["zones"][&zone_key]["nodes"][&node_index]["type"].as_i64().unwrap_or(0);
            battle.insert("isFailProtect".into(), json!(super::sami_modes::retreat_cost(pkg, &current, kind).is_some()));
            if id == 3 {
                battle.insert("chestCnt".into(), json!(chest_count(&boxes)));
            }
        }
        battle.insert("boxInfo".into(), boxes);
        let mut runes = super::sami_chaos::battle_runes(pkg, &current, zone);
        runes.extend(super::sami_progress::battle_runes(state, pkg, &current));
        if let Some(node) = super::sami_chaos::battle_node(state, &map, &zone_key, &node_index) {
            runes.extend(super::sami_totem::battle_runes(pkg, &current, &node));
            let chars = super::sami_totem::battle_temp_chars(pkg, &current, &node, now);
            if !chars.is_empty() {
                battle.insert("tmpChar".into(), Value::Array(chars));
            }
        }
        if let Some(existing) = battle.get_mut("unKeepBuff").and_then(Value::as_array_mut) {
            existing.extend(runes);
        }
    }
    player["pending"] = Value::Array(pending);
    if theme == "rogue_1" {
        let mut current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
        let mut battle = player["pending"][event_index]["content"]["battle"].take();
        super::phantom_battle::start(
            pkg, &mut current, &mut player, &detail, &stage, &battle_id, &mut battle, now,
        );
        player["pending"][event_index]["content"]["battle"] = battle;
        state.set_value(&["rlv2", "current", "buff", "capsule"], current["buff"]["capsule"].take())?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    if stage_missing {
        state.set_value(&["rlv2", "current", "map"], map)?;
    }
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId": battle_id,
            "stage": stage,
            "zone": zone,
            "position": { "x": x, "y": y },
            "node": node_index,
            "ts": now,
            "huntMark": hunt_mark,
        }),
    )?;
    if theme == "rogue_5" && (super::jiyuan_mechanics::trial(&stage) || super::jiyuan_mechanics::duel(&stage)) {
        crate::ext::ext_set(
            state,
            &["rlv2", "battle", "candleSquad"],
            json!(super::jiyuan_mechanics::squad_members(squad)),
        )?;
    }
    if story_battle {
        super::blackstream_story::battle_started(state)?;
    }
    if hunt_mark {
        crate::ext::ext_remove(state, super::blackstream_relics::HUNT_MARK_EVENT)?;
    }
    if theme == "rogue_6" {
        super::mercenary::record_squad(state, squad)?;
        super::blackstream_battle::prepare(state, pkg, squad)?;
    }
    Ok(battle_id)
}

/// 解密并结算集成战略战斗。
pub fn battle_finish_with_data(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    data: &str,
    sky_snapshot: Option<&str>,
) -> Result<(BattleOutcome, BattleFinishOutcome), RuleError> {
    let login_time = dtnext_rules_core::report::login_time_of(state);
    let report = dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据无效"))?;
    fn counts(
        report: &Value,
        branch: &str,
        id: &str,
        kind: Option<&str>,
    ) -> std::collections::BTreeMap<String, i64> {
        let mut result = std::collections::BTreeMap::new();
        for row in report["battleData"]["stats"][branch]
            .as_array()
            .into_iter()
            .flatten()
        {
            let key = &row["Key"];
            if kind.is_some_and(|kind| {
                key["counterType"].as_str() != Some(kind) && key["counterType"].as_i64() != Some(0)
            }) || key["isInvalidKilled"].as_bool() == Some(true)
            {
                continue;
            }
            let Some(id) = key[id].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(n) = row["Value"].as_i64().filter(|&n| n > 0) else {
                continue;
            };
            let total = result.entry(id.to_owned()).or_insert(0_i64);
            *total = total.saturating_add(n);
        }
        result
    }
    let active = crate::ext::ext_get(state, &["rlv2", "battle"]);
    let sky_battle = active.as_ref().is_some_and(|battle| {
        battle["stage"].as_str().is_some_and(|stage| stage.starts_with("ro5_sv_"))
    });
    if sky_battle
        && report["battleId"].as_str() != active.as_ref().and_then(|battle| battle["battleId"].as_str())
    {
        return Err(RuleError::bad_request("战报与当前祸乱战斗不匹配"));
    }
    let outcome = BattleOutcome {
        sky_snapshot: sky_snapshot.filter(|_| sky_battle).and_then(super::portal::sky_battle::decode),
        sky_counts: sky_battle.then(|| super::portal::sky_battle::counts(&report)).flatten(),
        complete_state: report
            .get("completeState")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        kill_cnt: report.get("killCnt").and_then(Value::as_i64).unwrap_or(0),
        leaked_enemies: report
            .pointer("/battleData/stats/enemyStats")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry.pointer("/Key/counterType").is_some_and(|kind| {
                    kind.as_i64() == Some(2) || kind.as_str() == Some("REACH_EXIT")
                })
            })
            .filter_map(|entry| entry.get("Value").and_then(Value::as_i64))
            .fold(0_i64, |sum, count| sum.saturating_add(count.max(0))),
        interrupt: report
            .get("interrupt")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        give_up: report
            .get("giveUp")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        deployments: counts(&report, "charStats", "charId", Some("SPAWN")),
        skill_triggers: counts(&report, "skillTrigStats", "skillId", None),
        enemy_kills: counts(&report, "enemyStats", "enemyId", Some("HP_ZERO")),
        radian_kill_event: super::training::stage_event_count(&report),
        jiyuan: super::jiyuan_mechanics::battle_report(&report),
        blackstream_dog_exits: super::blackstream_difficulty::dog_exit_count(&report),
        blackstream_trader_escaped: super::blackstream_battle::trader_escaped(&report),
        blackstream_ending_facts: super::blackstream_story::battle_facts(pkg, &report),
        blackstream_artifact_kills: super::blackstream_relics::triggers::artifact_kills(&report),
        blackstream_hp_left: report
            .pointer("/battleData/stats/leftHp")
            .and_then(Value::as_i64)
            .filter(|left| *left >= 0),
        phantom: if current_theme(state).as_deref() == Some("rogue_1") {
            super::phantom_battle::report(pkg, &report)
        } else {
            Default::default()
        },
        sarkaz: if current_theme(state).as_deref() == Some(super::sarkaz_mechanics::THEME) {
            super::sarkaz_relics::battle_facts(pkg, &report)
        } else {
            Default::default()
        },
        caerula_knight_lost: super::caerula_story::knight_lost(&report),
        caerula_healing: report.pointer("/battleData/stats/totalHeal")
            .and_then(Value::as_f64).map_or(0, |heal| (heal.max(0.0) * 1000.0).round() as i64),
        caerula_drifter_escapes: super::caerula_archive::drifter_escapes(&report),
        caerula_endbook_facts: super::caerula_story::endbook_battle_facts(&report),
        caerula_relic_kills: logged_counter(&report, super::caerula_combat::BATTLE_KILL_COUNTER),
        sami_box_gold: if current_theme(state).as_deref() == Some("rogue_3") {
            state.get(&["rlv2", "current"])
                .map_or(0, |current| super::sami_chaos::box_gold(pkg, &current, &report))
        } else { 0 },
    };
    let finish = battle_finish(state, pkg, now, &outcome)?;
    Ok((outcome, finish))
}

pub(super) fn logged_counter(report: &Value, suffix: &str) -> i64 {
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let values = info
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["Key"].as_str()?, &entry["Value"])));
    let keyed = info
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value));
    values
        .chain(keyed)
        .filter(|(key, _)| key.rsplit(',').next() == Some(suffix))
        .filter_map(|(_, value)| value.as_i64())
        .max()
        .unwrap_or(0)
        .clamp(0, 999)
}

/// 胜利时即时结算经验和等级，转入 BATTLE_REWARD。失败或终战转入 GAME_SETTLE。
pub fn battle_finish(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    outcome: &BattleOutcome,
) -> Result<BattleFinishOutcome, RuleError> {
    let mut candidate = state.fork();
    let result = battle_finish_inner(&mut candidate, pkg, now, outcome)?;
    super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
    *state = candidate;
    Ok(result)
}

fn battle_finish_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    outcome: &BattleOutcome,
) -> Result<BattleFinishOutcome, RuleError> {
    let theme = common::require_theme(state)?;
    let mut player = common::require_player(state)?;
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Err(RuleError::bad_request("当前没有进行中的集成战略战斗"));
    }
    let pending = common::pending_events(&player);
    let Some(position) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE"))
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略战斗"));
    };
    let battle_event = pending[position]["index"].as_str().map(str::to_owned);
    let Some(snapshot) = crate::ext::ext_get(state, &["rlv2", "battle"]) else {
        return Err(RuleError::bad_request("战斗上下文已丢失"));
    };
    let zone = snapshot.get("zone").and_then(Value::as_i64).unwrap_or(0);
    let node_index = snapshot
        .get("node")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let node = state.get(&[
        "rlv2",
        "current",
        "map",
        "zones",
        &zone.to_string(),
        "nodes",
        &node_index,
    ]);
    let node_type = node
        .as_ref()
        .and_then(|node| node.get("type"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let zone_end = node
        .as_ref()
        .and_then(|node| node.get("zone_end"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let stage = snapshot
        .get("stage")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let hunt = snapshot.get("hunt").and_then(Value::as_bool) == Some(true);
    let hunt_boss = snapshot.get("huntBoss").and_then(Value::as_bool) == Some(true);
    let ending = match theme.as_str() {
        "rogue_1" => state
            .get(&["rlv2", "current"])
            .and_then(|current| super::phantom_endings::stage_ending(&current, zone, stage))
            .map(str::to_owned),
        super::sarkaz_mechanics::THEME => state
            .get(&["rlv2", "current"])
            .and_then(|current| super::sarkaz_story::stage_ending(&current, zone, stage))
            .map(str::to_owned),
        "rogue_2" => state
            .get(&["rlv2", "current"])
            .and_then(|current| super::caerula_story::stage_ending(&current, zone, stage))
            .map(str::to_owned),
        super::sami_story::THEME => {
            let current = state.get(&["rlv2", "current"])
                .ok_or_else(|| RuleError::internal("萨米对局状态缺失"))?;
            super::sami_story::stage_ending(stage, zone, &current).map(str::to_owned)
        }
        "rogue_5" => super::training::jiyuan_ending(pkg, stage),
        "rogue_6" => {
            let current = state
                .get(&["rlv2", "current"])
                .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
            super::blackstream_story::stage_ending(stage, zone, &current).map(str::to_owned)
        }
        _ => None,
    };
    let terminal_sarkaz = theme == super::sarkaz_mechanics::THEME
        && stage == super::sarkaz_rescue::TERMINAL_STAGE
        && state.get(&["rlv2", "current", "map", "zones", &zone.to_string(), "id"])
            .is_some_and(|zone| zone == super::sarkaz_rescue::TERMINAL_ZONE);
    let final_battle = if terminal_sarkaz {
        true
    } else if theme == super::sami_story::THEME {
        ending.is_some() && state.get(&["rlv2", "current"])
            .is_none_or(|current| super::sami_story::next_floor(&current, zone).is_none())
    } else if matches!(theme.as_str(), "rogue_1" | "rogue_2" | super::sarkaz_mechanics::THEME | "rogue_6") {
        ending.is_some()
    } else if theme == "rogue_5" {
        zone_end && ending.is_some()
            && state.get(&["rlv2", "current"])
                .is_none_or(|current| !super::jiyuan_mechanics::continues(&current, zone))
    } else {
        zone_end || node_type & 4 != 0
    };
    let island = theme == "rogue_6"
        && !hunt
        && super::blackstream_story::is_island(state, &zone.to_string(), &node_index);
    let duel = theme == "rogue_6" && stage.starts_with("ro6_duel_");
    let rl06_base = if theme == "rogue_6" {
        let region = if (1000..=1005).contains(&zone) {
            zone
        } else {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"])
                .unwrap_or(1000)
        };
        super::blackstream_bands::battle_base_rewards(
            stage,
            region - 999 + i64::from(island),
            node_type,
            hunt,
        )
    } else {
        None
        };
    let candle_trial = theme == "rogue_5" && super::jiyuan_mechanics::trial(stage);
    let sky_battle = theme == "rogue_5" && stage.starts_with("ro5_sv_");
    let sarkaz_duel = theme == super::sarkaz_mechanics::THEME && node_type == 262_144;
    let sarkaz_draw = sarkaz_duel && outcome.jiyuan.duel_result == 2
        && !outcome.give_up && !outcome.interrupt;
    let jiyuan_duel = theme == "rogue_5" && super::jiyuan_mechanics::duel(stage);
    let jiyuan_draw = jiyuan_duel && outcome.jiyuan.duel_result == 2
        && !outcome.give_up && !outcome.interrupt;
    let jiyuan_recall = theme == "rogue_5" && stage == super::jiyuan_mechanics::RECALL_STAGE;
    let rl05_base = (theme == "rogue_5")
        .then(|| super::jiyuan_combat::base_rewards(stage, zone, node_type))
        .flatten();
    let mut victory = if duel || sky_battle {
        outcome.perfect() && !outcome.give_up && !outcome.interrupt
    } else if sarkaz_duel {
        (outcome.jiyuan.duel_result == 3 || (outcome.jiyuan.duel_result == 0 && outcome.perfect()))
            && !outcome.give_up && !outcome.interrupt
    } else if jiyuan_duel {
        outcome.jiyuan.duel_result == 3
            && outcome.victory()
            && !outcome.give_up
            && !outcome.interrupt
    } else {
        outcome.victory()
            && (!matches!(theme.as_str(), "rogue_1" | "rogue_2" | "rogue_3" | super::sarkaz_mechanics::THEME | "rogue_5" | "rogue_6")
                || (!outcome.give_up && !outcome.interrupt))
    };
    let mut battle_damage = (0_i64, 0_i64);
    let mut caerula_battle = super::caerula_combat::PostBattle::default();
    if theme == "rogue_2" {
        let mut current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        super::caerula_commission::battle_dice(pkg, &mut current, &mut player, &pending[position], outcome);
        caerula_battle = super::caerula_combat::finish(
            state, pkg, &mut current, &mut player, zone, outcome,
            !final_battle && !zone_end && node_type & 4 == 0,
        )?;
        battle_damage = caerula_battle.damage;
        super::caerula_archive::lose_hp(state, caerula_battle.hp_cost);
        if caerula_battle.protected || player["property"]["hp"]["current"].as_i64() == Some(0) {
            victory = false;
        }
        for (kind, count) in [("GOLD", caerula_battle.gold), ("POPULATION", caerula_battle.hope)] {
            if count > 0 {
                super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_GET", kind, count);
            }
        }
        super::caerula_archive::battle(state, pkg, &snapshot, outcome, stage, victory, battle_damage.1)?;
        super::caerula_commission::battle(pkg, &mut player, &snapshot, outcome, victory);
        if victory && snapshot["caerulaHighmore"].as_bool() == Some(true) {
            run_counter_add(state, &["highmoreWins"], 1);
        }
        if victory {
            run_counter_add(state, &["wonStages", stage], 1);
        }
    }
    if theme == super::sarkaz_mechanics::THEME && !sarkaz_duel && !outcome.give_up && !outcome.interrupt {
        let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
        let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0).max(0);
        // leftHp 已按敌人的目标价值结算，漏敌人数另用于任务计数。
        let loss = outcome.blackstream_hp_left.map_or_else(
            || outcome.sarkaz.exit_damage,
            |left| hp.saturating_add(shield).saturating_sub(left).max(0),
        );
        battle_damage = (loss.min(shield), (loss - shield).clamp(0, hp));
        add_property_i64(&mut player, "shield", -battle_damage.0);
        add_hp(&mut player, "current", -battle_damage.1);
        victory &= hp > battle_damage.1;
    }
    if terminal_sarkaz {
        victory = false;
        super::sarkaz_rescue::mark_terminal_defeat(state)?;
    }
    if theme == "rogue_5" && !candle_trial && !jiyuan_duel && !sky_battle
        && !outcome.give_up && !outcome.interrupt
    {
        if let Some(left) = outcome.blackstream_hp_left {
            let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0).max(0);
            let loss = hp.saturating_add(shield).saturating_sub(left).max(0);
            battle_damage = (loss.min(shield), loss.saturating_sub(shield).clamp(0, hp));
            add_property_i64(&mut player, "shield", -battle_damage.0);
            add_hp(&mut player, "current", -battle_damage.1);
            victory &= hp > battle_damage.1;
        }
    }
    let mut observed_hp_loss = None;
    let phantom = if theme == "rogue_1" {
        let effects = super::phantom_battle::finish(
            state, &mut player, &pending[position]["content"]["battle"], outcome, victory,
        )?;
        battle_damage = (effects.shield_loss, effects.hp_loss);
        victory &= !effects.lethal;
        run_counter_add(state, &["enemyEscapes"], outcome.leaked_enemies);
        effects
    } else {
        Default::default()
    };
    let mut sami_perfect = outcome.perfect();
    // GAME_SETTLE 摘要的 cntBattle*/cntKillEnemy/cntPerfectBattle
    // 不能由 trace 推导（官方与到达数有偏差），在战斗结束时累加到 dnExt.rlv2.run.*。
    let battle_slot = if hunt && !hunt_boss {
        None
    } else if node_type & 4 != 0 {
        Some("boss")
    } else if node_type & 2 != 0 {
        Some("elite")
    } else if node_type & 1 != 0 {
        Some("normal")
    } else {
        None
    };
    if let Some(slot) = battle_slot.filter(|_| theme != "rogue_6") {
        run_counter_add(state, &["battles", slot], 1);
    }
    run_counter_add(state, &["killEnemy"], outcome.kill_cnt);
    let event_index = next_event_index(state)?;
    let mut push_messages = Vec::new();
    let mut sami_hp_delta = 0;
    if theme == "rogue_3" && !outcome.interrupt
        && (!outcome.give_up || state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("CHALLENGE"))
    {
        let mut current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        if let Some(left) = outcome.blackstream_hp_left {
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0).max(0);
            let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
            let portal_leak = if super::sami_story::portal_variation(&current, &zone.to_string()) == Some("variation_6") {
                outcome.leaked_enemies
            } else {
                0
            };
            let loss = hp.saturating_add(shield).saturating_sub(left).max(0)
                .saturating_add(portal_leak).min(hp.saturating_add(shield));
            battle_damage = (loss.min(shield), loss.saturating_sub(shield).max(0));
            add_property_i64(&mut player, "shield", -battle_damage.0);
            add_hp(&mut player, "current", -battle_damage.1);
            sami_perfect = battle_damage.1 == 0;
            victory &= hp > battle_damage.1;
        }
        sami_perfect &= victory;
        let before = current["module"]["chaos"]["value"].as_i64().unwrap_or(0);
        super::sami_chaos::battle_result(&mut current, pkg, sami_perfect);
        super::sami_chaos::growth_reward(state, pkg, &current, &mut player, before);
        super::sami_chaos::record_changes(state, pkg, &current, now)?;
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
        super::sami_modes::record_battle(state, &snapshot, outcome, victory, sami_perfect);
        if !victory {
            discard_shop_loot(&mut player, node_type);
            player["property"]["conPerfectBattle"] = json!(0);
        }
        // 撤退和终局都不进入常规胜利奖励，但调查熟练度仍按本场击杀结算。
        if (!victory || final_battle) && super::sami_modes::investigation(&current).is_some() {
            let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme)
                .ok_or_else(|| RuleError::internal("缺少萨米主题内容"))?;
            let rows = super::sami_modes::level_table(&detail, &current)
                .ok_or_else(|| RuleError::internal("缺少调查等级表"))?;
            let exp = super::sami_modes::battle_exp(state, pkg, &current, node_type, outcome, victory, stage)
                .ok_or_else(|| RuleError::internal("缺少调查击杀熟练度配置"))?;
            let exp = super::sami_progress::battle_exp(state, pkg, &current, exp);
            let bonuses = super::phantom_battle::relic_modifiers(pkg, &current, "up_reward", "rogue_3_exp");
            let before = player["property"]["level"].as_i64().unwrap_or(1);
            let earn = apply_battle_exp(&mut player["property"], &rows, sami_perfect, &bonuses, Some(exp));
            run_counter_add(state, &["samiExp"], earn["exp"].as_i64().unwrap_or(0));
            if !victory && !final_battle && super::sami_modes::retreat(
                state, pkg, &current, &mut player, node_type, battle_event.as_deref(), zone, &node_index,
            )? {
                let levels = player["property"]["level"].as_i64().unwrap_or(before) - before;
                if levels > 0 {
                    let mut groups = Vec::new();
                    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
                    super::sami_modes::level_rewards(&detail, &current, battle_id, now, levels, &mut groups);
                    for group in groups {
                        push_messages.extend(super::battle_reward::grant_reward_item(
                            state, pkg, &theme, &detail, &mut player, &mut current, &group["items"][0], now,
                        )?);
                    }
                    state.set_value(&["rlv2", "current", "player"], player)?;
                    for key in ["inventory", "buff", "module", "troop"] {
                        if let Some(value) = current.get(key) {
                            if state.get(&["rlv2", "current", key]).as_ref() != Some(value) {
                                state.set_value(&["rlv2", "current", key], value.clone())?;
                            }
                        }
                    }
                }
                return Ok(BattleFinishOutcome { victory: false, final_battle: false, push_messages });
            }
        }
        if victory {
            sami_hp_delta = super::sami_chaos::victory_effects(
                state, pkg, &mut current, &mut player, snapshot["battleId"].as_str().unwrap_or_default(),
            )?;
            run_counter_add(state, &["wonStages", stage], 1);
            if sami_perfect {
                super::sami_progress::perfect_battle(state, pkg, &current["game"], &mut player);
            }
        }
    }
    let blackstream_current = if theme == "rogue_6" {
        let mut current = state.get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        if !duel && !outcome.give_up && !outcome.interrupt && outcome.blackstream_dog_exits > 0
        {
            let before = current["module"]["gridZone"]["stepRemain"].clone();
            super::blackstream_difficulty::apply_battle_ap_penalty(
                pkg,
                &mut current,
                outcome.blackstream_dog_exits,
            );
            let after = &current["module"]["gridZone"]["stepRemain"];
            if *after != before {
                state.set_value(
                    &["rlv2", "current", "module", "gridZone", "stepRemain"],
                    after.clone(),
                )?;
            }
        }
        if !duel {
            let hp = player["property"]["hp"]["current"]
                .as_i64()
                .unwrap_or(0)
                .max(0);
            let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
            if !outcome.give_up && !outcome.interrupt {
                if let Some(left) = outcome.blackstream_hp_left {
                    let loss = hp.saturating_add(shield).saturating_sub(left).max(0);
                    let hp_loss = loss.saturating_sub(shield).clamp(0, hp);
                    battle_damage = (loss.min(shield), hp_loss);
                    add_property_i64(&mut player, "shield", -battle_damage.0);
                    add_hp(&mut player, "current", -hp_loss);
                    observed_hp_loss = Some(hp_loss);
                } else if outcome.perfect() {
                    observed_hp_loss = Some(0);
                }
                let extra =
                    scrap::apply_leak_penalty(&current, &mut player, outcome.leaked_enemies);
                battle_damage.0 = battle_damage.0.saturating_add(extra.0);
                battle_damage.1 = battle_damage.1.saturating_add(extra.1);
                observed_hp_loss = observed_hp_loss.map(|loss| loss.saturating_add(extra.1));
            }
        }
        if battle_damage.1 > 0
            && player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                == Some(0)
        {
            victory = false;
        }
        if !outcome.give_up && !outcome.interrupt {
            super::blackstream_relic_archive::record_battle(
                state,
                pkg,
                &current,
                &snapshot,
                stage,
                victory,
                observed_hp_loss,
            )?;
        }
        Some(current)
    } else {
        None
    };
    // 以结算后的实际扣血为准，仅损失护盾仍算完美。
    let perfect = victory && match theme.as_str() {
        "rogue_3" => sami_perfect && battle_damage.1 == 0,
        _ => outcome.perfect_after_damage(battle_damage),
    };
    if let Some(mut current) = blackstream_current {
        if matches!(node_type, EV_BATTLE_SHOP | EV_SHOP)
            && map::shop_stages(&theme).is_some_and(|stages| stages.contains(&stage))
        {
            super::blackstream_battle::settle_shop_loot(&mut player, outcome);
            super::blackstream_battle::close_shop(
                state, &current, &zone.to_string(), &node_index, victory,
            )?;
        }
        push_messages.extend(scrap::on_battle(&mut current, perfect)?);
        scrap::save(state, &current)?;
        if let Some(leave) = super::mercenary::retire(state, &snapshot)? {
            push_messages.push(leave);
        }
        if duel && victory {
            let deployed = outcome.deployments.keys().cloned().collect();
            super::blackstream_battle::lock_deployed(state, pkg, &snapshot, &deployed)?;
        }
    }
    if theme == "rogue_6" || (matches!(theme.as_str(), super::sarkaz_mechanics::THEME | "rogue_5") && !outcome.give_up && !outcome.interrupt) {
        if theme == "rogue_5" {
            run_counter_add(state, &["enemyEscapes"], outcome.leaked_enemies);
        }
        for (branch, counts) in [
            ("charDeployments", &outcome.deployments),
            ("skillTriggers", &outcome.skill_triggers),
            ("enemyKills", &outcome.enemy_kills),
        ] {
            for (id, count) in counts {
                run_counter_add(state, &[branch, id], *count);
                if branch == "charDeployments" {
                    if id.starts_with("char_") {
                        run_counter_add(state, &["deployments"], *count);
                    }
                    if theme == "rogue_5" && id.starts_with("token_10020_ling_soul") {
                        run_counter_add(state, &["summonDeployments", "char_2023_ling"], *count);
                    }
                }
            }
        }
        if victory {
            run_counter_add(state, &["wonStages", stage], 1);
            if theme == "rogue_6" && node_type == 134_217_728 {
                run_counter_add(state, &["visitedNodeTypes", "BATTLE_SAVAGE"], 1);
            }
        }
        if theme == "rogue_4" {
            run_counter_add(state, &["sarkaz", "enemyEscape"], outcome.leaked_enemies);
        }
    }
    if theme == "rogue_2" && !outcome.give_up && !outcome.interrupt {
        push_messages.extend(super::caerula_story::after_battle(state, pkg, &mut player, zone, outcome, now)?);
    }
    if theme == "rogue_6" && !outcome.give_up && !outcome.interrupt {
        push_messages.extend(super::blackstream_story::after_battle(
            state,
            pkg,
            &mut player,
            stage,
            island,
            victory,
            &outcome.blackstream_ending_facts,
            now,
        )?);
    }
    if theme == "rogue_6" && victory && !matches!(stage, "ro6_b_5" | "ro6_b_5_b") {
        if let Some(slot) = battle_slot {
            run_counter_add(state, &["battles", slot], 1);
        }
    }
    if victory && matches!(theme.as_str(), "rogue_5" | "rogue_6") {
        let current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        super::training::victory(
            state,
            &current,
            &snapshot,
            node_type,
            zone,
            &node_index,
            outcome.radian_kill_event,
        )?;
    }
    if theme == "rogue_5" && !outcome.give_up && !outcome.interrupt {
        if let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) {
            super::jiyuan_mechanics::settle_stele(
                state,
                pkg,
                &detail,
                outcome.jiyuan.body_defeated,
                outcome.jiyuan.body_hp,
                now,
            )?;
        }
    }
    if victory {
        let candle_chars: &[String] = if candle_trial {
            &outcome.jiyuan.candle_survivors
        } else if theme == "rogue_5" && matches!(stage, "ro5_duel_3" | "ro5_duel_4") {
            &outcome.jiyuan.duel_candle_chars
        } else {
            &[]
        };
        let gained = super::jiyuan_mechanics::apply_battle_candles(state, &snapshot, candle_chars)?;
        if theme == "rogue_5" {
            super::jiyuan_combat::advance_battle_layers(state, pkg, sky_battle, gained)?;
        }
    }
    if theme == "rogue_6" && !outcome.give_up && !outcome.interrupt {
        let mut current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        let before = current["inventory"].clone();
        push_messages.extend(super::blackstream_relics::triggers::battle_layers(
            state,
            pkg,
            &mut current,
            &mut player,
            stage,
            snapshot["battleId"].as_str().unwrap_or_default(),
            victory,
            perfect,
            hunt,
            outcome.blackstream_artifact_kills,
            now,
        )?);
        if current["inventory"] != before {
            state.set_value(
                &["rlv2", "current", "inventory"],
                current["inventory"].take(),
            )?;
        }
    }
    if hunt {
        push_messages.extend(super::blackstream_mechanics::finish_hunt(
            state,
            pkg,
            &mut player,
            victory,
            now,
        )?);
    }
    if theme == "rogue_6" && victory && !hunt {
        let wandering = super::portal::is_wandering_resident(state, zone, &node_index);
        push_messages.extend(super::portal::settle_resident_victory(
            state,
            zone,
            &node_index,
        )?);
        if !wandering {
            push_messages.extend(super::blackstream_mechanics::clear_weather(
                state,
                pkg,
                &mut player,
                zone,
                &node_index,
                now,
            )?);
        }
    }
    run_counter_add(state, &["perfectBattle"], i64::from(perfect));
    let streak = player["property"]["conPerfectBattle"].as_i64().unwrap_or(0);
    player["property"]["conPerfectBattle"] = json!(if perfect { streak.saturating_add(1) } else { 0 });
    let mut recovered = 0;
    if theme == super::sarkaz_mechanics::THEME && !victory && !final_battle
        && !outcome.give_up && !outcome.interrupt
    {
        if let (Some(node), Some(detail)) = (node.as_ref(), pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme)) {
            let current = super::sarkaz_mechanics::current(state)?;
            if let Some(protection) = super::sarkaz_rescue::protection(pkg, &detail, &current, zone, node, stage) {
                recovered = protection.consume(state, &mut player, zone, &node_index)?;
            }
        }
    }
    let fail_protect = ["rlv2", "run", "battleFailProtected"];
    if theme == "rogue_6"
        && !victory
        && !outcome.give_up
        && !outcome.interrupt
        && !final_battle
        && !zone_end
        && !duel
        && !hunt
        && node_type & 4 == 0
        && crate::ext::ext_get_i64(state, &fail_protect).unwrap_or(0) == 0
        && state.get(&["rlv2", "current"]).is_some_and(|current| {
            !super::blackstream_relics::buffs(pkg, &current, "battle_fail_protect").is_empty()
        })
    {
        let before = player
            .pointer("/property/hp/current")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        add_hp(&mut player, "current", 1);
        clamp_hp_current(&mut player);
        let after = player
            .pointer("/property/hp/current")
            .and_then(Value::as_i64)
            .unwrap_or(before);
        if after > before {
            recovered = after - before;
            crate::ext::ext_set_i64(state, &fail_protect, 1)?;
            if let Some(mut current) = state.get(&["rlv2", "current"]) {
                super::blackstream_relics::mark_used(&mut current, "rogue_6_relic_legacy_94");
                state.set_value(
                    &["rlv2", "current", "inventory", "relic"],
                    current["inventory"]["relic"].take(),
                )?;
            }
        }
    }
    let has_reward = (victory && !final_battle)
        || duel
        || sky_battle
        || candle_trial
        || jiyuan_duel
        || sarkaz_duel
        || recovered > 0
        || caerula_battle.protected;
    if !victory && theme != "rogue_3" {
        discard_shop_loot(&mut player, node_type);
    }
    let event = if has_reward {
        let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
            return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
        };
        let rows = if theme == "rogue_3" {
            state.get(&["rlv2", "current"])
                .as_ref()
                .and_then(|current| super::sami_modes::level_table(&detail, current))
                .unwrap_or_else(|| player_level_table(&detail))
        } else {
            player_level_table(&detail)
        };
        let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
        let mut earn = if !victory && !jiyuan_draw {
            json!({"damage":0,"hp":0,"shield":0,"exp":0,"populationMax":0,"squadCapacity":0,"maxHpUp":0})
        } else {
            let unlocked = (theme == "rogue_6")
                .then(|| super::development::run_unlocked(state))
                .flatten();
            let mut exp_bonus =
                super::development::display_values(pkg, unlocked.as_ref(), "display_exp");
            if theme == "rogue_1" {
                exp_bonus.push(super::development::phantom_display_total(state, pkg, "display_exp"));
                if let Some(current) = state.get(&["rlv2", "current"]) {
                    exp_bonus.extend(super::phantom_battle::relic_modifiers(pkg, &current, "up_reward", "rogue_1_exp"));
                    if node_type & 4 != 0 {
                        exp_bonus.extend(super::phantom_battle::boss_exp(pkg, &current));
                    }
                }
                if phantom.capsule == 3 {
                    exp_bonus.push(100);
                }
            }
            if theme == super::sarkaz_mechanics::THEME {
                let current = super::sarkaz_mechanics::current(state)?;
                exp_bonus.push(super::sarkaz_mechanics::battle_exp_bonus(state, pkg, &current));
                exp_bonus.extend(super::sarkaz_relics::battle_exp_bonus(pkg, &current));
            }
            if theme == "rogue_2" {
                if let Some(current) = state.get(&["rlv2", "current"]) {
                    super::caerula_combat::adjust_exp(&current, zone, &mut exp_bonus);
                    let unlocked = super::caerula_progress::run_development(state);
                    // 认知塑造的四个 10% 节点分别乘算，官服 116/128/142 为 14/14/17。
                    exp_bonus.extend(super::development::theme_display_values(
                        pkg, &theme, unlocked.as_ref(), "display_exp",
                    ));
                    let band_bonus = super::caerula_difficulty::band_buffs(pkg, &current)
                        .filter(|buff| buff.key == "up_reward" && buff.text("id").as_deref() == Some("rogue_2_exp"))
                        .filter_map(|buff| buff.num("up")).map(|value| (value * 100.0).round() as i64)
                        .sum::<i64>();
                    exp_bonus.push(band_bonus);
                }
            }
            if theme == "rogue_6" {
                if let Some(current) = state.get(&["rlv2", "current"]) {
                    exp_bonus.extend(super::blackstream_relics::reward_bonus(
                        pkg,
                        &current,
                        "rogue_6_exp",
                    ));
                }
            }
            let before = property["level"].as_i64().unwrap_or(1);
            let sami_exp = if theme == "rogue_3" {
                let current = state
                    .get(&["rlv2", "current"])
                    .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
                let exp = super::sami_modes::battle_exp(state, pkg, &current, node_type, outcome, victory, stage)
                    .unwrap_or_else(|| super::sami_chaos::battle_exp(&current, zone, node_type, stage));
                exp_bonus.extend(super::phantom_battle::relic_modifiers(pkg, &current, "up_reward", "rogue_3_exp"));
                let exp = super::sami_progress::battle_exp(state, pkg, &current, exp);
                Some(exp)
            } else {
                None
            };
            let earn = apply_battle_exp(
                &mut property,
                &rows,
                perfect,
                &exp_bonus,
                if theme == "rogue_1" {
                    super::phantom_battle::base_rewards(stage, zone, node_type, perfect)
                        .map(|(exp, _)| exp)
                } else if theme == "rogue_2" {
                    Some(super::caerula_combat::battle_exp(stage))
                } else if theme == super::sarkaz_mechanics::THEME {
                    Some(super::sarkaz_mechanics::battle_exp(stage))
                } else if theme == "rogue_5" {
                    let base = rl05_base.map_or(0, |(exp, _)| exp);
                    let bonus = if let Some(current) = state.get(&["rlv2", "current"]) {
                        super::jiyuan_combat::exp_bonus(state, pkg, &current, stage, node_type)
                    } else {
                        Vec::new()
                    };
                    Some(super::jiyuan_combat::apply_bonus(base, &bonus))
                } else {
                    sami_exp.or(rl06_base.map(|(exp, _)| exp))
                },
            );
            if theme == "rogue_3" {
                run_counter_add(state, &["samiExp"], earn["exp"].as_i64().unwrap_or(0));
            }
            if theme == "rogue_2" {
                run_counter_add(state, &["expEarned"], earn["exp"].as_i64().unwrap_or(0));
                run_counter_add(state, &["hopeGained"], earn["populationMax"].as_i64().unwrap_or(0));
                super::caerula_archive::record_capacity(state, &property)?;
                if let Some(current) = state.get(&["rlv2", "current"]) {
                    super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_GET", "POPULATION", earn["populationMax"].as_i64().unwrap_or(0));
                }
            }
            if theme == "rogue_1" {
                run_counter_add(state, &["hopeGained"], earn["populationMax"].as_i64().unwrap_or(0));
                run_counter_add(state, &["phantomExp"], earn["exp"].as_i64().unwrap_or(0));
            }
            if matches!(theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
                run_counter_add(
                    state,
                    &["levelUps"],
                    (property["level"].as_i64().unwrap_or(before) - before).max(0),
                );
            }
            if theme == "rogue_6" {
                run_counter_add(
                    state,
                    &["hopeGained"],
                    earn["populationMax"].as_i64().unwrap_or(0),
                );
                super::blackstream_relic_archive::record_max(
                    state,
                    "maxCapacity",
                    property["capacity"].as_i64().unwrap_or(0),
                )?;
            }
            earn
        };
        if battle_damage != (0, 0) {
            earn["damage"] = json!(battle_damage.1);
            for (key, damage) in [("shield", battle_damage.0), ("hp", battle_damage.1)] {
                earn[key] = json!(earn[key].as_i64().unwrap_or(0).saturating_sub(damage));
            }
        }
        if recovered > 0 {
            earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0) + recovered);
        }
        if sami_hp_delta != 0 {
            earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0) + sami_hp_delta);
        }
        if phantom.hp_reward > 0 {
            earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0) + phantom.hp_reward);
        }
        if caerula_battle.hp != 0 {
            earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0) + caerula_battle.hp);
        }
        if caerula_battle.hope != 0 {
            earn["populationMax"] = json!(earn["populationMax"].as_i64().unwrap_or(0) + caerula_battle.hope);
        }
        if theme == "rogue_2" && perfect {
            let hp = property["hp"]["current"].as_i64().unwrap_or(0) - caerula_battle.hp;
            super::caerula_progress::perfect_battle_shield(state, &mut property, &mut earn, hp);
        }
        if theme == "rogue_6"
            && (victory || duel || recovered > 0)
            && !outcome.give_up
            && !outcome.interrupt
        {
            if let Some(current) = state.get(&["rlv2", "current"]) {
                super::blackstream_bands::command_recovery(pkg, &current, &mut property, &mut earn);
            }
        }
        let before_level = player["property"]["level"].as_i64().unwrap_or(1);
        player["property"] = property;
        let mut rl05_loot = (0, 0);
        if theme == "rogue_5" && victory {
            if let Some(mut current) = state.get(&["rlv2", "current"]) {
                super::jiyuan_combat::level_rewards(state, pkg, &mut current, &mut player, before_level, now)?;
                if !jiyuan_duel {
                    super::jiyuan_combat::battle_recovery(pkg, &current, &mut player, &mut earn);
                }
                let (loot, sculpture_damage) = super::jiyuan_combat::settle_battle_loot(
                    state, pkg, &current, outcome, &mut player, &mut earn,
                );
                rl05_loot = loot;
                if sculpture_damage {
                    push_messages.push(push::empty("rlv2BattleEventSimpleEvilTemple"));
                }
            }
        }
        let sarkaz_rewards = if theme == super::sarkaz_mechanics::THEME {
            let mut current = super::sarkaz_mechanics::current(state)?;
            let level = player["property"]["level"].as_i64().unwrap_or(before_level);
            let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
            let rewards = if victory || sarkaz_draw {
                super::sarkaz_mechanics::battle_rewards(pkg, &current, now, battle_id, node_type, outcome, sarkaz_draw, perfect)
            } else {
                Vec::new()
            };
            super::sarkaz_relics::battle_finished(
                state, pkg, &detail, &mut current, &mut player, stage, node_type,
                victory, perfect, outcome, before_level, level, now,
            )?;
            super::sarkaz_mechanics::finish_battle(pkg, &mut current, before_level, level);
            if victory {
                super::sarkaz_era::extend(&mut current, outcome.sarkaz.maze_exits);
                if outcome.enemy_kills.get("enemy_2091_skzgds").copied().unwrap_or(0) > 0 {
                    push_messages.extend(super::sarkaz_era::start_prosperity(state, pkg, &mut current, now)?);
                }
                push_messages.extend(super::sarkaz_story::battle_story(
                    state, pkg, &mut current, &detail, &mut player, stage, outcome, now,
                )?);
            }
            for section in ["inventory", "module", "troop", "buff", "map"] {
                if !current[section].is_null() {
                    state.set_value(&["rlv2", "current", section], current[section].take())?;
                }
            }
            rewards
        } else {
            Vec::new()
        };
        if theme == "rogue_6" {
            if let Some(current) = state.get(&["rlv2", "current"]) {
                super::blackstream_relics::triggers::level_rewards(
                    pkg,
                    &current,
                    &mut player,
                    before_level,
                );
            }
        }
        if theme != "rogue_2" {
            record_step_battle(state, &player, &snapshot, victory, perfect, battle_damage.1, earn["exp"].as_i64())?;
        }
        let gold = rl06_base.map_or(0, |(_, gold)| gold);
        let gold = if theme == "rogue_6" && victory {
            state.get(&["rlv2", "current"]).map_or(gold, |current| {
                super::blackstream_relics::triggers::battle_gold(state, pkg, &current, gold)
            })
        } else {
            gold
        };
        let reward_event = json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE_REWARD",
            "content": { "battleReward": {
                "earn": earn,
                "rewards": if sarkaz_draw {
                    sarkaz_rewards
                } else if jiyuan_draw {
                    let mut rewards = Vec::new();
                    let copper_gift = if let Some(current) = state.get(&["rlv2", "current"]) {
                        super::jiyuan_combat::append_gold(pkg, &current, rl05_base.map_or(0, |base| base.1), &mut rewards);
                        super::jiyuan_copper::battle_drops(pkg, &current, &mut rewards)
                    } else {
                        None
                    };
                    rewards.extend(super::jiyuan_combat::duel_rewards(
                        state, pkg, &detail, &snapshot, outcome.jiyuan.duel_group, false, now,
                    )?);
                    super::jiyuan_combat::tag_rewards(&mut rewards, (0, 0), copper_gift);
                    rewards
                } else if !victory {
                    Vec::new()
                } else if hunt && !hunt_boss {
                    let mut rewards = super::blackstream_mechanics::hunt_reward(&detail, now, stage);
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
                    }.filter(|_| !stage.contains("_dlc"));
                    let mut rewards = scrap::battle_rewards(state, pkg, &detail, now, &snapshot, scrap_source);
                    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
                    super::blackstream_bands::ordinary_battle_rewards(
                        &detail, stage, gold, now, battle_id, &mut rewards,
                    );
                    if let Some(current) = state.get(&["rlv2", "current"]) {
                        let hunt_mark = super::blackstream_relics::HUNT_MARK;
                        if snapshot["huntMark"].as_bool() == Some(true)
                            && !super::blackstream_mechanics::has_relic(&current, hunt_mark)
                        {
                            rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":hunt_mark,"count":1,"sub":0}]}));
                        }
                        super::blackstream_relics::triggers::battle_drops(state, pkg, &detail, &current,
                            &snapshot, stage, node_type, zone, now, &mut rewards);
                        if let Some(reward) = super::blackstream_bands::geology_battle_reward(
                            state, pkg, &current, now, battle_id, rewards.len(),
                        ) {
                            rewards.push(reward);
                        }
                    }
                    if !hunt {
                        super::blackstream_story::extra_battle_reward(state, &detail, stage, island, now, battle_id, &mut rewards);
                    }
                    if snapshot["fertileHope"].as_bool() == Some(true) {
                        if let Some(id) = scrap::random_id(pkg, |_| true, now, &format!("fertile|{}", snapshot["battleId"])) {
                            rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]}));
                        }
                    }
                    rewards
                } else if theme == "rogue_2" {
                    let current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("对局状态缺失"))?;
                    super::caerula_combat::rewards(state, pkg, &detail, &current, &snapshot, node_type, zone, now, outcome)?
                } else if sky_battle {
                    let current = state.get(&["rlv2", "current"])
                        .ok_or_else(|| RuleError::internal("岁兽残识对局缺失"))?;
                    let mut rewards = super::portal::sky_battle_rewards(
                        state, &detail,
                        &current,
                        now,
                        snapshot["battleId"].as_str().unwrap_or_default(),
                    )?;
                    super::jiyuan_combat::append_gold(pkg, &current, rl05_base.map_or(0, |base| base.1), &mut rewards);
                    let copper_gift = super::jiyuan_copper::battle_drops(pkg, &current, &mut rewards);
                    super::jiyuan_combat::tag_rewards(&mut rewards, rl05_loot, copper_gift);
                    rewards
                } else if theme == super::sarkaz_mechanics::THEME {
                    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
                    let mut rewards = sarkaz_rewards;
                    super::battle_reward::append_recruit_ticket_rewards(state, pkg, &detail, &theme, now, battle_id, &mut rewards)?;
                    rewards
                } else if theme == "rogue_5" {
                    let mut rewards = Vec::new();
                    if let Some(current) = state.get(&["rlv2", "current"]) {
                        super::jiyuan_combat::append_gold(pkg, &current, rl05_base.map_or(0, |base| base.1), &mut rewards);
                        if jiyuan_duel {
                            rewards.extend(super::jiyuan_combat::duel_rewards(
                                state, pkg, &detail, &snapshot, outcome.jiyuan.duel_group, true, now,
                            )?);
                        }
                    }
                    let mut rewards = super::jiyuan_mechanics::battle_rewards(
                        &detail,
                        stage,
                        now,
                        snapshot["battleId"].as_str().unwrap_or_default(),
                        rewards,
                    );
                    let ordinary = !jiyuan_duel && !candle_trial && !jiyuan_recall && stage != "ro5_dv_5";
                    if ordinary {
                        super::battle_reward::append_recruit_ticket_rewards(
                            state,
                            pkg,
                            &detail,
                            &theme,
                            now,
                            snapshot["battleId"].as_str().unwrap_or_default(),
                            &mut rewards,
                        )?;
                        let key = format!("battle-copper|{}", snapshot["battleId"]);
                        let mut rng = SeededRng::new(seed(now, &theme, &key));
                        let elite = node_type & 2 != 0;
                        if elite || (node_type & 1 != 0 && rng_chance(&mut rng, 0.3)) {
                            if let Some((id, _)) = super::jiyuan_copper::stock_coin(&detail, now, &key, !elite && zone <= 2) {
                                rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                            }
                        }
                        if elite {
                            let current = state.get(&["rlv2", "current"])
                                .ok_or_else(|| RuleError::internal("界园对局缺失"))?;
                            let pool = super::jiyuan_mechanics::relic_pool(state, &detail, &current, false);
                            let config = active_pool_config(state, &theme)?;
                            if let Some(index) = pool_index(&mut rng, &pool, config.as_ref(), PoolKind::ItemRelic) {
                                let id = &pool[index];
                                rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                            }
                        }
                    }
                    let copper_gift = if ordinary || jiyuan_duel {
                        state.get(&["rlv2", "current"]).and_then(|current| {
                            super::jiyuan_copper::battle_drops(pkg, &current, &mut rewards)
                        })
                    } else {
                        None
                    };
                    super::jiyuan_combat::tag_rewards(&mut rewards, rl05_loot, copper_gift);
                    rewards
                } else if theme == "rogue_1" {
                    super::phantom_battle::battle_rewards(
                        state, pkg, &detail, &snapshot, &phantom, node_type, zone_end, now,
                    )?
                } else {
                    let mut rewards = Vec::new();
                    if theme == super::sami_story::THEME && stage == "ro3_ev_8" {
                        rewards.push(json!({"index":0,"done":0,"items":[{"id":super::sami_story::FLUID,"count":1,"sub":0}]}));
                    }
                    let mut ordinary_rewards = true;
                    if theme == "rogue_3" {
                        let current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("对局状态缺失"))?;
                        let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
                        let levels = player["property"]["level"].as_i64().unwrap_or(before_level) - before_level;
                        super::sami_modes::level_rewards(&detail, &current, battle_id, now, levels, &mut rewards);
                        for items in super::sami_chaos::battle_rewards(
                            state, pkg, &detail, &current, node_type, zone, battle_id, now,
                        ) {
                            rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
                        }
                        let node = super::sami_chaos::battle_node(state, &current["map"], &zone.to_string(), &node_index);
                        if let Some(node) = node {
                            for item in rewards.iter_mut().filter_map(|group| group["items"].as_array_mut()).flatten() {
                                let count = super::sami_totem::scale_node_reward(
                                    pkg, &node, item["id"].as_str().unwrap_or_default(), item["count"].as_i64().unwrap_or(0),
                                );
                                item["count"] = json!(count);
                            }
                            for item in super::sami_totem::node_effect_rewards(pkg, &node, now) {
                                rewards.push(json!({"index":rewards.len(),"done":0,"items":[item]}));
                            }
                        }
                        let investigation = super::sami_modes::investigation(&current);
                        if investigation.is_some() && node_type & 4 != 0 {
                            super::sami_modes::boss_tools(pkg, &detail, &current, battle_id, now, &mut rewards);
                        }
                        ordinary_rewards = matches!(investigation, None | Some(2));
                        if matches!(investigation, None | Some(3)) && outcome.sami_box_gold > 0 {
                            let index = rewards.len().min(1);
                            rewards.insert(index, json!({"index":index,"done":0,"items":[{"id":"rogue_3_gold","count":outcome.sami_box_gold,"sub":0}],"exDrop":1}));
                            for (index, reward) in rewards.iter_mut().enumerate().skip(index + 1) {
                                reward["index"] = json!(index);
                            }
                        }
                    }
                    if ordinary_rewards && !duel && !candle_trial {
                        super::battle_reward::append_recruit_ticket_rewards(
                            state,
                            pkg,
                            &detail,
                            &theme,
                            now,
                            snapshot["battleId"].as_str().unwrap_or_default(),
                            &mut rewards,
                        )?;
                    }
                    rewards
                },
                "show": if theme == "rogue_1" { "2" } else { "1" },
                "state": 0,
            } }
        });
        if theme == "rogue_1" {
            super::phantom_opening::refresh_mission(state, pkg, &mut player);
        }
        reward_event
    } else {
        state.set_value(
            &["rlv2", "current", "player", "property"],
            player["property"].clone(),
        )?;
        if victory {
            if let Some(ending) = ending.as_deref() {
                player["toEnding"] = json!(ending);
                state.set_value(&["rlv2", "current", "player", "toEnding"], json!(ending))?;
                if theme == "rogue_2" {
                    super::caerula_story::record_endbook_battle(state, stage, ending, outcome.caerula_endbook_facts)?;
                }
            }
            if theme == "rogue_2" {
                if let Some(current) = state.get(&["rlv2", "current"]) {
                    let ending = player["toEnding"].as_str().unwrap_or_default().to_owned();
                    super::caerula_modes::finish_investigation(pkg, &current, &mut player, &snapshot, &ending);
                    if !player["innerMission"].is_null() {
                        state.set_value(&["rlv2", "current", "player", "innerMission"], player["innerMission"].clone())?;
                    }
                }
            }
        }
        if theme != "rogue_2" {
            record_step_battle(state, &player, &snapshot, victory, perfect, battle_damage.1, None)?;
        }
        if theme == "rogue_1" {
            super::phantom_opening::refresh_mission(state, pkg, &mut player);
        } else if theme == "rogue_3" {
            super::sami_modes::refresh_investigation_tasks(state, pkg)?;
            if let Some(tasks) = state.get(&["rlv2", "current", "player", "innerMission"]) {
                player["innerMission"] = tasks;
            }
        } else if theme == super::sarkaz_mechanics::THEME
            && state.get(&["rlv2", "current", "game", "mode"]).as_ref().and_then(Value::as_str) == Some("CHALLENGE")
        {
            // 摘要尚未生成，结局任务取本场确认的结局，不能读上一份 brief。
            let current = super::sarkaz_mechanics::current(state)?;
            let cleared = ending.as_deref().filter(|_| victory);
            player["innerMission"] = super::sarkaz_challenge::tasks(state, pkg, &current, cleared)?;
        } else if theme == "rogue_5" {
            if let Some(missions) = super::jiyuan_progress::challenge_missions(state, pkg) {
                player["innerMission"] = missions;
            }
        }
        if matches!(theme.as_str(), "rogue_1" | "rogue_4" | "rogue_5") && !player["innerMission"].is_null() {
            state.set_value(&["rlv2", "current", "player", "innerMission"], player["innerMission"].clone())?;
        }
        let summary = crate::rlv2::settle::build_summary(state, pkg, now, i64::from(victory))?;
        let event = summary.event(state, event_index);
        summary.save_brief(state)?;
        event
    };
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("战斗结算时待办队列缺失"))?;
    let position = pending
        .iter()
        .position(|event| {
            event["type"].as_str() == Some("BATTLE")
                && event["index"].as_str() == battle_event.as_deref()
        })
        .ok_or_else(|| RuleError::internal("战斗结算时待办事件缺失"))?;
    pending[position] = event;
    player["state"] = json!("PENDING");
    if duel {
        super::portal::finish_duel_node(state, zone, &node_index)?;
    }
    if sky_battle {
        super::portal::sky_battle::settle(
            state, zone, &node_index, stage, outcome.sky_snapshot.as_ref(), outcome.sky_counts, victory,
        )?;
        if !victory {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "sky", "failedBattle"], 1)?;
        }
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    super::collection::battle_finished(state, pkg, now, &snapshot, outcome, victory, perfect)?;
    if has_reward {
        super::sarkaz_challenge::update(state, pkg)?;
        super::jiyuan_progress::update_challenge(state, pkg)?;
    }
    crate::ext::ext_remove(state, &["rlv2", "battle"])?;
    Ok(BattleFinishOutcome {
        victory,
        final_battle,
        push_messages,
    })
}

// 开战时客户端已经收到免费货架。即使失败保护允许继续探索，也不能在领奖后返回该货架。
fn discard_shop_loot(player: &mut Value, node_type: i64) {
    if matches!(node_type, EV_BATTLE_SHOP | EV_SHOP) {
        if let Some(pending) = player["pending"].as_array_mut() {
            pending.retain(|event| event["type"] != "BATTLE_SHOP");
        }
    }
}

fn record_step_battle(
    state: &mut PlayerState,
    player: &Value,
    snapshot: &Value,
    victory: bool,
    perfect: bool,
    hp_loss: i64,
    exp: Option<i64>,
) -> Result<(), RuleError> {
    // 同一坐标可能被多次访问，战斗与之后的招募按全局轨迹序号关联。
    let Some(index) = player["trace"].as_array().and_then(|trace| trace.iter().rposition(|entry| {
        entry["zone"] == snapshot["zone"] && entry["position"] == snapshot["position"]
    })) else {
        return Ok(());
    };
    let mut battle = json!({
        "stage": snapshot["stage"],
        "state": if victory { 3 } else { 2 },
        "squadChars": snapshot["squadChars"].as_array().map(Vec::as_slice).unwrap_or_default(),
        "prefect": i64::from(perfect),
        "damage": hp_loss,
        "costHP": hp_loss,
        "endBookDetail": {},
    });
    if victory {
        if let Some(exp) = exp {
            battle["exp"] = json!(exp);
        }
        battle["leastHP"] = player["property"]["hp"]["current"].clone();
    }
    crate::ext::ext_set(state, &["rlv2", "run", "steps", &index.to_string(), "battle"], battle)?;
    Ok(())
}

/// 各主题提供关卡经验，按指挥等级表逐级扣除经验并发放升级属性。
fn apply_battle_exp(
    property: &mut Value,
    rows: &[LevelRow],
    perfect: bool,
    bonuses: &[i64],
    base: Option<i64>,
) -> Value {
    let mut level = property.get("level").and_then(Value::as_i64).unwrap_or(1);
    let max_level = property
        .get("maxLevel")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX);
    let next_req = rows
        .iter()
        .find(|row| row.level == level + 1)
        .map(|row| row.exp)
        .unwrap_or(10);
    let basic = base.unwrap_or(next_req + if perfect { 3 } else { 0 });
    let (multiplier, divisor) = bonuses.iter().fold((1i64, 1i64), |(n, d), p| {
        (n.saturating_mul(100 + p), d.saturating_mul(100))
    });
    let gained = (basic.saturating_mul(multiplier) / divisor).max(i64::from(basic > 0));
    let before_exp = property.get("exp").and_then(Value::as_i64).unwrap_or(0);
    let before_level = level;
    let mut exp = before_exp + gained;
    let mut population_up = 0i64;
    let mut squad_capacity_up = 0i64;
    let mut max_hp_up = 0i64;
    while level < max_level {
        let Some(row) = rows.iter().find(|row| row.level == level + 1) else {
            break;
        };
        if row.exp <= 0 || exp < row.exp {
            break;
        }
        exp -= row.exp;
        level += 1;
        population_up += row.population_up;
        squad_capacity_up += row.squad_capacity_up;
        max_hp_up += row.max_hp_up;
    }
    let add = |value: &mut Value, key: &str, amount: i64| {
        if amount == 0 {
            return;
        }
        if let Some(obj) = value.as_object_mut() {
            let current = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
            obj.insert(key.to_string(), json!(current + amount));
        }
    };
    add(property, "exp", exp - before_exp);
    add(property, "level", level - before_level);
    if population_up != 0 {
        if let Some(population) = property.get_mut("population") {
            add(population, "max", population_up);
        }
    }
    if squad_capacity_up != 0 {
        add(property, "capacity", squad_capacity_up);
    }
    if max_hp_up != 0 {
        if let Some(hp) = property.get_mut("hp") {
            add(hp, "max", max_hp_up);
            add(hp, "current", max_hp_up);
        }
    }
    json!({
        "damage": 0,
        "hp": 0,
        "shield": 0,
        "exp": gained,
        "populationMax": population_up,
        "squadCapacity": squad_capacity_up,
        "maxHpUp": max_hp_up,
    })
}

/// 内容包 DetailConst.PlayerLevelTable（dict<等级, PlayerLevelData>）。
pub(super) fn player_level_table(detail: &Record<'_>) -> Vec<LevelRow> {
    let Some(consts) = detail.table("DetailConst") else {
        return Vec::new();
    };
    let Some(rows) = consts.list("PlayerLevelTable") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else { continue };
        let (Some(level), Some(value)) = (entry.i64("Key"), entry.table("Value")) else {
            continue;
        };
        out.push(LevelRow {
            level,
            exp: value.i64("Exp").unwrap_or(0),
            population_up: value.i64("PopulationUp").unwrap_or(0),
            squad_capacity_up: value.i64("SquadCapacityUp").unwrap_or(0),
            max_hp_up: value.i64("MaxHpUp").unwrap_or(0),
        });
    }
    out.sort_by_key(|row| row.level);
    out
}

/// 官服开战时才补齐节点关卡，选关规则未知。这里按时间、主题、层与坐标从对应前缀池抽取。
fn pick_battle_stage(
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    x: i64,
    y: i64,
    node_type: i64,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Result<String, RuleError> {
    let Some(num) = theme.strip_prefix("rogue_") else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let kind = if node_type & 4 != 0 {
        "b"
    } else if node_type & 2 != 0 {
        "e"
    } else {
        "n"
    };
    let prefix = format!("ro{num}_{kind}_{zone}_");
    let pool = stage_pool(detail, &prefix);
    if pool.is_empty() {
        return Err(RuleError::bad_request("该节点没有可用的战斗关卡"));
    }
    let rng_seed = seed(now, theme, &format!("battle-stage|{zone}|{x}|{y}"));
    let mut rng = SeededRng::new(rng_seed);
    let kind = match kind {
        "b" => PoolKind::StageBoss,
        "e" => PoolKind::StageElite,
        _ => PoolKind::StageNormal,
    };
    let Some(index) = pool_index(&mut rng, &pool, pool_config, kind) else {
        return Err(RuleError::bad_request("该战斗关卡池没有启用的候选"));
    };
    Ok(pool[index].clone())
}

/// 官服使用 UUID，客户端将其视为不透明字符串。这里按时间、主题、层与坐标生成。
pub(super) fn battle_id_for(now: i64, theme: &str, zone: i64, x: i64, y: i64) -> String {
    let high = seed(now, theme, &format!("battleId|{zone}|{x}|{y}"));
    let low = seed(now, theme, &format!("battleId2|{zone}|{x}|{y}"));
    let hex = format!("{high:016x}{low:016x}");
    format!("{}-{}-11ee-ae17-{}", &hex[0..8], &hex[8..12], &hex[20..32])
}
