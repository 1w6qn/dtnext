use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use dtnext_rules_core::prelude::*;
use super::exploration::{LandingIntent, LandingPlan, RouteKeySpend, node_position_is, plan_landing};
use super::*;
use super::map::stage_pool;
use super::runtime::{pending::{EventId, PendingQueue}};

pub(in crate::rlv2) use crate::rlv2::inventory::layers;
pub(super) use setup::chests::{chest_traps, roll_chests, ChestRules, decode_chests};

pub(in crate::rlv2) fn chest_count(boxes: &Value) -> i64 {
    boxes.object_values().filter_map(Value::as_i64).sum()
}

mod outcome;
pub(in crate::rlv2) use outcome::{damage, facts};
pub(in crate::rlv2) use policy::experience;
pub(in crate::rlv2) mod rewards;
pub(super) use rewards::extend_collectible_choices;
pub(in crate::rlv2) mod setup;
pub(super) mod policy;
use policy::{BattleRules, finish::{BattlePhase, FinishInput, FinishRules, Resolution}, start::{MovePhase, QueuePhase}};
use damage::Damage;
pub use facts::BattleOutcome;
pub(super) use facts::{logged_counter, simple_counter};

#[derive(Debug, Clone)]
pub struct BattleFinishOutcome {
    pub victory: bool,
    pub final_battle: bool,
    pub push_messages: Vec<Value>,
}

#[derive(Default)]
pub(in crate::rlv2) struct LevelRow {
    pub(super) level: i64,
    pub(super) exp: i64,
    pub(super) population_up: i64,
    pub(super) squad_capacity_up: i64,
    pub(super) max_hp_up: i64,
}

/// 官服以目标坐标对应的地图关卡为准。
pub fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
    squad: &Value,
) -> RuleResult<String> {
    let theme = current_theme(state).unwrap_or_default();
    let hooks = BattleRules::for_theme(&theme).start;
    hooks.validate_move()?;
    hooks.validate_squad(state, squad)?;
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        let id = start_battle_at_node(candidate, pkg, now, to)?;
        hooks.before_moved_squad(candidate, pkg, squad)?;
        record_battle_squad(candidate, pkg, squad)?;
        hooks.after_moved_squad(candidate, pkg, squad)?;
        Ok(id)
    })
}

fn trace_visit(player: &Value, zone: i64, position: &Value) -> Option<usize> {
    player["trace"].as_array()?.iter().rposition(|step| step["zone"].as_i64() == Some(zone) && &step["position"] == position)
}

fn resolve_slot(pkg: &Package, troop: &Value, slot: &Value) -> Option<Value> {
    let inst = &slot["charInstId"];
    let key = inst.as_str().map(str::to_owned).or_else(|| inst.as_i64().map(|n| n.to_string()))?;
    let member = troop.get(&key)?;
    let character = member.field_str("charId")?;
    let form = slot.field_str("currentTmpl").filter(|id| member["tmpl"].get(*id).is_some())
        .or_else(|| member.field_str("currentTmpl")).filter(|s| !s.is_empty());
    let request = slot.field_str("currentTmpl").and_then(|id| slot["tmpl"].get(id)).filter(|p| p.is_object()).unwrap_or(slot);
    let profile = form.and_then(|id| member["tmpl"].get(id)).filter(|p| p.is_object()).unwrap_or(member);
    let index = request.field_i64("skillIndex").or_else(|| profile.field_i64("defaultSkillIndex"));
    let skill = index.and_then(|i| usize::try_from(i).ok()).and_then(|i| profile["skills"].get(i))
        .filter(|s| s["unlock"].as_i64() != Some(0) && s["unlock"].as_bool() != Some(false));
    let effective = (member["evolvePhase"].i64_or_zero(), member["level"].i64_or_zero());
    let equip = request.get("currentEquip").unwrap_or(&profile["currentEquip"]).as_str().and_then(|id| {
        let (native, _) = dtnext_rules_core::equipment::lookup(pkg, id)?;
        let owned = profile["equip"].get(id).or_else(|| member["equip"].get(id))?;
        (effective >= (native.unlock_phase, native.unlock_level)
            && (native.template_id == form.unwrap_or(character) || native.char_id == character && form.is_none())
            && owned["locked"].as_i64() != Some(1) && owned["locked"].as_bool() != Some(true))
            .then(|| json!({"id":id,"level":owned["level"]}))
    });
    Some(json!({"instId":key,"charId":character,"currentTmpl":form,"phase":member["upgradePhase"].i64_or_zero(),
        "evolvePhase":effective.0,"level":effective.1,"skillIndex":index,"skill":skill.map(|s| &s["skillId"]),
        "skillLevel":member["mainSkillLvl"],"specializeLevel":skill.and_then(|s| s.field_i64("specializeLevel")),
        "equip":equip}))
}

fn trace_squad(snapshot: &Value) -> Value {
    if let Some(slots) = snapshot["squad"].as_array() {
        return json!(slots.iter().map(|slot| {
            let mut row = json!({"charId":slot["charId"],"phase":slot["phase"]});
            if let Some(form) = slot.field_str("currentTmpl") { row["currentTmpl"] = json!(form); }
            row
        }).collect::<Vec<_>>());
    }
    snapshot.get("squadChars").cloned().unwrap_or_else(|| json!([]))
}

pub(super) fn record_battle_squad(state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
    let current = common::require_current(state)?;
    let player = &current["player"];
    let troop = &current["troop"]["chars"];
    let mut snapshot = crate::ext::ext_get(state, &["rlv2", "battle"]).or_internal("开战后缺少战斗上下文")?;
    let zone = snapshot["zone"].i64_or_zero();
    let visit = trace_visit(player, zone, &snapshot["position"]);
    snapshot["visit"] = json!(visit);
    let property = &player["property"];
    snapshot["baseline"] = json!({"hp":property["hp"],"shield":property["shield"],"temporary":current["buff"]["tmpHP"]});
    let node_id = snapshot.field_str("node").unwrap_or_default().to_owned();
    let node = &current["map"]["zones"][zone.to_string()]["nodes"][&node_id];
    if let Some(kind) = node.field_i64("type") { snapshot["kind"] = json!(kind); }
    if let Some(end) = node.field_bool("zone_end") { snapshot["zoneEnd"] = json!(end); }
    let queue = PendingQueue::view(player);
    if let Some((index,event)) = crate::rlv2::runtime::pending::started_battle(queue,snapshot.field_str("eventId")) {
        snapshot["eventId"] = json!(EventId::read(event)?.as_str());
        if let Some(parent) = queue.get(index+1).filter(|ev| ev["type"] == "BATTLE_SHOP") {
            snapshot["parentEvent"] = json!(EventId::read(parent)?.as_str());
            snapshot["origin"] = json!("merchant");
        }
    }
    if snapshot["hunt"] == true { snapshot["origin"] = json!("hunt"); }
    if snapshot.field_str("businessKey").is_none() {
        // Hunt can start on an existing grid event with an externally supplied opaque ID.
        let theme = current["game"].field_str("theme").or_internal("缺少战斗主题")?;
        let stage = snapshot.field_str("stage").unwrap_or_default().to_owned();
        let place = crate::rlv2::exploration::visit_key(player, zone, snapshot["position"]["x"].i64_or_zero(), snapshot["position"]["y"].i64_or_zero(), false);
        let scope = setup::InstanceKey::reserve(state, theme, &place)?;
        scope.install(&mut snapshot, &stage);
    }
    let theme = current["game"].field_str("theme").or_internal("战斗缺少主题")?;
    let encounter = policy::finish::EncounterSetup {
        stage: snapshot.field_str("stage").or_internal("战斗缺少已选关卡")?, node_index: &node_id, zone,
        kind: snapshot["kind"].i64_or_zero(), zone_end: snapshot.field_bool("zoneEnd") == Some(true),
        hunt: snapshot.field_bool("hunt") == Some(true),
    };
    let rule = BattleRules::for_theme(theme).finish.describe(state, pkg, &encounter)?;
    snapshot["encounter"] = serde_json::to_value(&rule)?;
    snapshot["squad"] = Value::Array(squad["slots"].array_items().filter_map(|slot| resolve_slot(pkg,troop,slot)).collect());
    crate::ext::ext_set(state, &["rlv2", "battle"], snapshot)?;
    Ok(())
}

fn zone_nodes<'a>(map: &'a Value, zone: &str) -> RuleResult<&'a Map<String, Value>> {
    map["zones"][zone]["nodes"].as_object().or_bad_request("当前层地图不存在")
}

pub(super) fn start_battle_at_node(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, to: &Value,
) -> RuleResult<String> {
    let theme = common::require_playable_theme(state, pkg)?;
    let current = common::require_current(state)?;
    let landing = plan_landing(state, pkg, &current, &theme, to, LandingIntent::Battle)?;
    start_battle_for_landing(state, pkg, now, &theme, current, landing)
}

pub(in crate::rlv2) fn start_battle_at_grid_landing(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, landing: LandingPlan,
) -> RuleResult<String> {
    let theme = common::require_playable_theme(state, pkg)?;
    let current = common::require_current(state)?;
    start_battle_for_landing(state, pkg, now, &theme, current, landing)
}

fn start_battle_for_landing(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, theme: &str,
    mut current: Value, landing: LandingPlan,
) -> RuleResult<String> {
    let hooks = BattleRules::for_theme(theme).start;
    let pool_config = active_pool_config(state, theme)?;
    let mut player = common::player_from_current(&current)?;
    let mut map = current.get("map").cloned().or_bad_request("当前没有地图")?;
    let (zone, x, y) = (landing.zone, landing.x, landing.y);
    let node_index = landing.index.as_str();
    let (node_type, public_type, stage_zone) = (landing.kind, landing.public_kind, landing.stage_zone);
    let visit = crate::rlv2::exploration::visit_key(&player, zone, x, y, true);
    let scope = setup::InstanceKey::reserve(state, theme, &visit)?;
    let detail = common::theme_detail(pkg, theme)?;
    let story_stage = hooks.stage_override(&detail, &current, zone, node_type)?;
    let stage_id = match story_stage.or_else(|| landing.public_stage.clone()).or_else(|| landing.truth_stage.clone()) {
        Some(stage) => stage,
        None => {
            let ty = if node_type & 0b111 != 0 {
                node_type
            } else {
                public_type
            };
            RuleError::reject_if(ty & 0b111 == 0, "迷雾节点缺少关卡信息，请先进入该层")?;
            pick_battle_stage(
                &detail,
                theme,
                stage_zone,
                ty,
                scope.battle("", "stage"),
                pool_config.as_ref(),
            )?
        }
    };
    hooks.preflight_stage(pkg, &stage_id, zone, &current)?;
    let cost = landing.begin(state, pkg, theme, &detail, &mut current, now)?;
    let sky_zone = landing.sky;
    let key_edge = cost.key_edge;
    hooks.landed_property(&current, &mut player);
    if let Some(spend) = &cost.key_spend {
        match spend {
            RouteKeySpend::Vision => {
                state.save_present(&current, &[RunSection::Module])?;
            }
            RouteKeySpend::Consumable => {
                hooks.spent_route_item(pkg, &detail, &current, &mut player);
                state.save_present(&current, &[RunSection::Inventory])?;
            }
        }
    }
    landing.project_node(&mut map, now, Some(&stage_id))?;
    landing.reveal(state, pkg, theme, super::exploration::vision_value(&current["module"]), &mut map)?;
    let event_index = next_event_index(state)?;
    let sky_battle = hooks.sky_visit(sky_zone, &stage_id);
    let battle_id = if sky_battle {
        battle_id_for(now, &format!("{theme}|{event_index}"), zone, x, y)
    } else {
        battle_id_for(now, theme, zone, x, y)
    };
    let event = EventId::sequence(event_index);
    let fight = setup::Start { id: &battle_id, scope: &scope, event: &event, stage: &stage_id, zone, node: node_index, x, y, now };
    {
        let mut phase = MovePhase {
            state, pkg, detail: &detail, current: &mut current, player: &mut player, map: &mut map,
            fight: &fight, kind: node_type, key_edge, sky: sky_zone, sky_battle,
        };
        hooks.node_entry(&mut phase)?;
        let sanity = phase.state.get(&["rlv2", "current", "module", "san", "sanity"])
            .and_then(|value| value.as_i64()).unwrap_or(100);
        landing.install_cursor(phase.player);
        hooks.before_moved_loadout(&mut phase);
        let mut loadout = setup::Loadout {
            dice: json!([1]), boxes: json!({}), temporary_chars: Vec::new(), sanity,
            runes: super::training_effects::battle_runes(phase.state, pkg, theme, zone),
        };
        hooks.moved_loadout(&mut phase, &mut loadout)?;
        let mut pending = PendingQueue::take(phase.player);
        pending.extend([loadout.moved(event_index)]);
        pending.install(phase.player);
        hooks.moved_ready(&mut phase)?;
    }
    state.save_part(RunSection::Player, player)?;
    state.save_part(RunSection::Map, map)?;
    state.save_changed(&current, RunSection::Module, &cost.module_before_visit)?;
    fight.save(state, None)?;
    let entered = common::require_current(state)?;
    super::monthly::dungeon_entered(state, pkg, &entered, zone, now)?;
    super::collection::visit_node(state, pkg, now, node_type)?;
    Ok(battle_id)
}

pub fn start_queued_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
) -> RuleResult<String> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        let theme = current_theme(candidate).unwrap_or_default();
        let hooks = BattleRules::for_theme(&theme).start;
        hooks.validate_squad(candidate, squad)?;
        let id = start_queued_battle_inner(candidate, pkg, now, stage_id, squad)?;
        hooks.queued_squad(candidate, pkg, squad)?;
        record_battle_squad(candidate, pkg, squad)?;
        Ok(id)
    })
}

fn start_queued_battle_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
) -> RuleResult<String> {
    let theme = common::require_playable_theme(state, pkg)?;
    let hooks = BattleRules::for_theme(&theme).start;
    if let Some(battle_id) = hooks.start_extra(state, pkg, now, stage_id, squad)? {
        return Ok(battle_id);
    }
    let mut player = common::require_player(state)?;
    RuleError::reject_if(player.field_str("state") != Some("PENDING"), "当前没有待启动的战斗事件")?;
    let mut pending = PendingQueue::from_player(&player);
    let (event_index, queued) = pending.find_kind(EventKind::Battle).or_bad_request("当前没有待启动的战斗事件")?;
    RuleError::reject_if(event_index != 0, "当前还有未处理的事件")?;
    let event = EventId::read(queued)?;
    let queued_id = Some(event.as_str());
    let battle = queued
        .get("content").and_then(|content| content.get("battle")).or_bad_request("战斗事件数据无效")?;
    RuleError::reject_if(battle.field_i64("state") != Some(0), "当前战斗事件已启动")?;

    let cursor = player.get("cursor").or_bad_request("当前游标不存在")?;
    let zone = cursor.field_i64("zone").filter(|zone| *zone > 0).or_bad_request("当前不在地图层")?;
    let position = cursor.field_object("position").or_bad_request("当前游标位置无效")?;
    let (Some(x), Some(y)) = (
        position.field_i64("x"),
        position.field_i64("y"),
    ) else {
        return Err(RuleError::bad_request("当前游标位置无效"));
    };
    let marker = hooks.queued_marker(state, queued_id);
    let mut map = state.run_part(RunSection::Map).or_bad_request("当前没有地图")?;
    let zone_key = zone.to_string();
    let shop_stages = super::map::shop_stages(&super::catalog::loaded(pkg)?.columns, &theme);
    let (node_index, node_stage) = zone_nodes(&map, &zone_key)?
        .iter()
        .find(|(_, node)| {
            node_position_is(node, x, y)
                && (marker.story || hooks.accepts_queued_node(node)
                    || node["type"].as_i64() == Some(32)
                    || (matches!(node["type"].as_i64(), Some(EV_BATTLE_SHOP | EV_SHOP))
                        && node["stage"].as_str().is_some_and(|stage| {
                            shop_stages.is_some_and(|stages| stages.contains(&stage))
                        })))
        })
        .map(|(index, node)| {
            (
                index.clone(),
                node.field_str("stage")
                    .filter(|stage| !stage.is_empty())
                    .map(str::to_string),
            )
        }).or_bad_request("当前游标不在待战节点")?;
    let stage_missing = node_stage.is_none();
    let stage = match (node_stage, stage_id.is_empty()) {
        (Some(stage), false) if stage != stage_id => {
            return Err(RuleError::bad_request("当前遭遇节点关卡与请求不匹配"));
        }
        (Some(stage), _) => stage,
        (None, false) => stage_id.to_string(),
        (None, true) => return Err(RuleError::bad_request("当前遭遇节点缺少关卡信息")),
    };
    let detail = pkg.rogue_detail(&theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
    let stage_exists = detail.list("Stages").is_some_and(|stages| {
        (0..stages.len()).any(|index| {
            stages.table(index).and_then(|entry| entry.str("Key")) == Some(stage.as_str())
        })
    });
    RuleError::reject_if(!stage_exists, "当前遭遇战关卡不属于该主题")?;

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

    RuleError::internal_if(marker.story && stage_missing, "命运节点缺少已选关卡")?;
    let visit = crate::rlv2::exploration::visit_key(&player, zone, x, y, false);
    let scope = setup::InstanceKey::reserve(state, &theme, &visit)?;
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    let battle = pending.events_mut()[event_index]
        .get_mut("content")
        .and_then(|content| content.get_mut("battle"))
        .and_then(Value::as_object_mut).or_bad_request("战斗事件数据无效")?;
    battle.insert("state".to_string(), json!(1));
    let fight = setup::Start { id: &battle_id, scope: &scope, event: &event, stage: &stage, zone, node: &node_index, x, y, now };
    {
        let mut phase = QueuePhase { state, pkg, detail: &detail, player: &mut player, map: &map, fight: &fight, theme: &theme };
        hooks.queued_authored(&mut phase, battle)?;
        setup::Loadout::complete_queued(battle, || super::training_effects::battle_runes(phase.state, pkg, &theme, zone));
        hooks.queued_after_defaults(&mut phase, battle)?;
        pending.install(phase.player);
        hooks.queued_ready(&mut phase, event_index)?;
    }
    state.save_part(RunSection::Player, player)?;
    if stage_missing {
        state.save_part(RunSection::Map, map)?;
    }
    fight.save(state, Some(marker.hunt))?;
    hooks.after_queue_save(state, pkg, &stage, squad, marker)?;
    let entered = common::require_current(state)?;
    super::monthly::dungeon_entered(state, pkg, &entered, zone, now)?;
    Ok(battle_id)
}

pub fn battle_finish_with_data(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    data: &str,
    sky_snapshot: Option<&str>,
) -> RuleResult<(BattleOutcome, BattleFinishOutcome)> {
    let login_time = dtnext_rules_core::report::login_time_of(state);
    let report = dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据无效"))?;
    let outcome = BattleOutcome::from_report(state, pkg, &report, sky_snapshot)?;
    let finish = battle_finish(state, pkg, now, &outcome)?;
    Ok((outcome, finish))
}

pub fn battle_finish(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    outcome: &BattleOutcome,
) -> RuleResult<BattleFinishOutcome> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        let theme = current_theme(candidate).unwrap_or_default();
        let rules = BattleRules::for_theme(&theme);
        let result = battle_finish_inner(candidate, pkg, now, outcome, rules)?;
        rules.finish.after_action(candidate, pkg)?;
        Ok(result)
    })
}

fn battle_finish_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    outcome: &BattleOutcome,
    rules: &BattleRules,
) -> RuleResult<BattleFinishOutcome> {
    let theme = common::require_theme(state)?;
    let mut player = common::require_player(state)?;
    RuleError::reject_if(player.field_str("state") != Some("PENDING"), "当前没有进行中的集成战略战斗")?;
    let pending = PendingQueue::from_player(&player);
    let snapshot = crate::ext::ext_get(state, &["rlv2", "battle"]).or_bad_request("战斗上下文已丢失")?;
    let (_,started)=crate::rlv2::runtime::pending::started_battle(pending.as_slice(),snapshot.field_str("eventId")).or_bad_request("当前没有进行中的集成战略战斗")?;
    let battle_event = started["index"].as_str();
    let zone = snapshot.field_i64("zone").unwrap_or(0);
    let node_index = snapshot.field_str("node").unwrap_or_default();
    let node = (common::MapNode{zone:common::ZoneId(zone),node:node_index}).read(state).map(|row|row.to_value());
    let kind = snapshot.field_i64("kind").or_else(|| node.as_ref().and_then(|n| n.field_i64("type"))).unwrap_or(0);
    let zone_end = snapshot.field_bool("zoneEnd").or_else(|| node.as_ref().and_then(|n| n.field_bool("zone_end"))).unwrap_or(false);
    let stage = snapshot.field_str("stage").unwrap_or_default();
    let hunt = snapshot.field_bool("hunt") == Some(true);
    let hunt_boss = snapshot.field_bool("huntBoss") == Some(true);
    // Battle counts do not follow map arrival counts. A roaming hunt is not a clear.
    let battle_slot = if hunt && !hunt_boss { None }
        else if kind & 4 != 0 { Some("boss") }
        else if kind & 2 != 0 { Some("elite") }
        else if kind & 1 != 0 { Some("normal") } else { None };
    let battle = FinishInput {
        theme: &theme, snapshot: &snapshot, started, event: battle_event, outcome, stage,
        node_index, node: node.as_ref(), kind, zone, zone_end, hunt, hunt_boss, battle_slot, now,
    };
    let hooks = rules.finish;
    let plan = if let Some(frozen) = snapshot.get("encounter") {
        serde_json::from_value(frozen.clone())?
    } else {
        // Old, already-started battles did not store a plan. Interpret their actual
        // stage, node and current run facts, never the displayed destination alone.
        hooks.describe(state, pkg, &policy::finish::EncounterSetup { stage, node_index, kind, zone, zone_end, hunt })?
    };
    let mut resolved = Resolution::new(plan, outcome);
    let mut push_messages = Vec::new();
    let mut phase = BattlePhase { state, pkg, battle: &battle, player: &mut player, pushes: &mut push_messages };
    hooks.early_damage(&mut phase, &mut resolved)?;
    run_counter_add(phase.state, &["facts", "battleAttempts"], 1);
    run_counter_add(phase.state, &["killEnemy"], outcome.kill_cnt);
    let event_index = next_event_index(phase.state)?;
    if hooks.after_attempt(&mut phase, &mut resolved)? {
        return Ok(BattleFinishOutcome { victory: false, final_battle: false, push_messages });
    }

    if let Some(category) = hooks.scored_slot(&battle, &resolved) {
        run_counter_add(phase.state, &["battles", category], 1);
    }
    // Perfect is a result of actual rule-applied damage, not a copy of client status.
    let perfect = resolved.perfect(outcome);
    hooks.after_verdict(&mut phase, &mut resolved, perfect)?;
    run_counter_add(phase.state, &["perfectBattle"], i64::from(perfect));
    let streak = phase.player["property"]["conPerfectBattle"].i64_or_zero();
    phase.player["property"]["conPerfectBattle"] = json!(if perfect { streak.saturating_add(1) } else { 0 });
    resolved.recovered = hooks.recovery(&mut phase, &resolved)?;
    let has_reward = resolved.queues_reward();
    if !resolved.victory && !hooks.owns_defeat_shop_cleanup() { phase.discard_shop_loot(); }

    let event = if has_reward {
        build_reward_event(&mut phase, &mut resolved, rules, perfect, event_index)?
    } else {
        build_terminal_event(&mut phase, &resolved, hooks, perfect, event_index)?
    };
    phase.player["pending"].as_array().or_internal("战斗结算时待办队列缺失")?;
    let mut pending = PendingQueue::take(phase.player);
    let replaced = if let Some(id) = battle_event {
        pending.replace(id, event)
    } else {
        pending.as_slice().iter().position(|row| row["type"] == "BATTLE" && row.field_str("index").is_none())
            .is_some_and(|position| pending.replace_at(position, event))
    };
    if !replaced { return Err(RuleError::internal("战斗结算时原始事件缺失")); }
    pending.install(phase.player);
    phase.player["state"] = json!("PENDING");
    hooks.before_player_save(&mut phase, &resolved)?;

    state.save_part(RunSection::Player, player)?;
    super::collection::battle_finished(state, pkg, now, &snapshot, outcome, resolved.victory, perfect)?;
    if has_reward { hooks.after_reward_commit(state, pkg)?; }
    crate::ext::ext_remove(state, &["rlv2", "battle"])?;
    Ok(BattleFinishOutcome { victory: resolved.victory, final_battle: resolved.verdict.final_battle, push_messages })
}

fn build_reward_event(
    p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, rules: &BattleRules, perfect: bool, seq: i64,
) -> RuleResult<Value> {
    let b = p.battle;
    let hooks = rules.finish;
    hooks.prepare_award(b, r)?;
    let detail = p.pkg.rogue_detail(b.theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{}", b.theme)))?;
    let rows = hooks.level_rows(p.state, &detail);
    let mut property = p.player.get("property").cloned().unwrap_or_else(|| json!({}));
    let mut earn = if r.victory || hooks.draws_earn_experience() && r.verdict.special.is_draw(b.outcome) {
        let before = property["level"].as_i64().unwrap_or(1);
        let xp = hooks.experience(p, r, perfect)?;
        let fixed=super::economy::take_squad_battle_experience(p.state,p.pkg,b.theme)?;
        let earn = apply_battle_exp(&mut property, &rows, perfect, &xp.bonuses, xp.base, fixed);
        hooks.record_gain(p, &property, &earn, before)?;
        earn
    } else {
        json!({"damage":0,"hp":0,"shield":0,"exp":0,"populationMax":0,"squadCapacity":0,"maxHpUp":0})
    };
    if r.damage != Damage::default() {
        earn["damage"] = json!(r.damage.hp);
        for (key, damage) in [("shield", r.damage.shield), ("hp", r.damage.hp)] {
            earn[key] = json!(earn[key].as_i64().unwrap_or(0).saturating_sub(damage));
        }
    }
    for (key, gain) in [("hp", r.recovered), ("hp", r.hp_gain), ("populationMax", r.hope_gain)] {
        if gain != 0 { earn[key] = json!(earn[key].i64_or_zero() + gain); }
    }
    hooks.apply_gain(p, r, &mut property, &mut earn, perfect)?;
    let before_level = p.player["property"]["level"].as_i64().unwrap_or(1);
    p.player["property"] = property;
    let mut extras = hooks.reward_effects(p, r, &detail, &mut earn, before_level, perfect)?;
    if hooks.record_trace() {
        record_step_battle(
            p.state, p.player, b.snapshot, r.victory, perfect, r.damage.hp, earn["exp"].as_i64(),
            b.outcome, None,
        )?;
    }
    extras.currency = hooks.reward_currency(p, r);
    let reward = rewards::RewardRequest {
        state: p.state, pkg: p.pkg, battle: b, result: r, player: p.player, before_level,
        detail: &detail, extras,
    }.event(rules.rewards, seq, earn)?;
    hooks.reward_ready(p);
    Ok(reward)
}

fn build_terminal_event(
    p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, hooks: &dyn FinishRules, perfect: bool, seq: i64,
) -> RuleResult<Value> {
    p.state.set_value(&["rlv2", "current", "player", "property"], &p.player["property"])?;
    let termination = if r.victory {
        let ending = r.verdict.ending.as_deref().filter(|_| r.verdict.final_battle)
            .or_internal("战斗已胜利，但没有终局裁决，不能记入默认结局")?;
        hooks.ending_verified(p, ending)?;
        let current = common::require_current(p.state)?;
        super::exploration::complete_visit(p.state, &current, p.player)?;
        super::route::RunTermination::Victory(ending)
    } else if p.battle.outcome.give_up {
        super::route::RunTermination::Retreated
    } else if p.battle.outcome.interrupt {
        super::route::RunTermination::Interrupted
    } else {
        super::route::RunTermination::Defeat
    };
    hooks.before_summary(p, r)?;
    if hooks.record_trace() {
        record_step_battle(
            p.state, p.player, p.battle.snapshot, r.victory, perfect, r.damage.hp, None,
            p.battle.outcome, if r.victory { r.verdict.ending.as_deref() } else { None },
        )?;
    }
    if hooks.summary_mission(p, r)? && !p.player["innerMission"].is_null() {
        p.state.set_value(&["rlv2", "current", "player", "innerMission"], &p.player["innerMission"])?;
    }
    let summary = super::settle::build_summary(p.state, p.pkg, p.battle.now, termination)?;
    let event = summary.event(p.state, seq)?;
    summary.save_brief(p.state)?;
    Ok(event)
}

fn record_step_battle(
    state: &mut PlayerState,
    player: &Value,
    snapshot: &Value,
    victory: bool,
    perfect: bool,
    hp_loss: i64,
    exp: Option<i64>,
    outcome: &BattleOutcome,
    ending: Option<&str>,
) -> RuleResult {
    // 同一坐标可能被多次访问，战斗与之后的招募按全局轨迹序号关联。
    let index = snapshot["visit"].as_u64().and_then(|i| usize::try_from(i).ok())
        .filter(|&i| player["trace"].get(i).is_some_and(|e| e["zone"] == snapshot["zone"] && e["position"] == snapshot["position"]))
        .or_else(|| trace_visit(player, snapshot["zone"].i64_or_zero(), &snapshot["position"]));
    let Some(index) = index else {
        return Ok(());
    };
    let mut battle = json!({
        "stage": snapshot["stage"],
        "state": if victory { 3 } else { 2 },
        "squadChars": trace_squad(snapshot),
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
    super::ending_details::note_battle(state, index, &battle, outcome, ending)?;
    crate::ext::ext_set(state, &["rlv2", "run", "steps", &index.to_string(), "battle"], battle)?;
    Ok(())
}

pub(super) fn advance_levels(
    rows: &[LevelRow],
    mut level: i64,
    max_level: i64,
    mut exp: i64,
    mut on_level: impl FnMut(&LevelRow),
) -> (i64, i64) {
    while level < max_level {
        let row = some_or!(rows.iter().find(|row| row.level == level + 1), break);
        if row.exp <= 0 || exp < row.exp {
            break;
        }
        exp -= row.exp;
        level += 1;
        on_level(row);
    }
    (level, exp)
}

impl LevelRow {
    pub(super) fn apply_stats(&self, property: &mut Value, sum: fn(i64, i64) -> i64) {
        let add = |value: Option<&mut Value>, key: &str, amount: i64| {
            if amount != 0 {
                if let Some(obj) = value.and_then(Value::as_object_mut) {
                    let old = obj.field_i64(key).unwrap_or(0);
                    obj.insert(key.into(), json!(sum(old, amount)));
                }
            }
        };
        add(property.get_mut("population"), "max", self.population_up);
        add(Some(property), "capacity", self.squad_capacity_up);
        for key in ["max", "current"] {
            add(property.get_mut("hp"), key, self.max_hp_up);
        }
    }
}

pub(in crate::rlv2) fn apply_battle_exp(
    property: &mut Value,
    rows: &[LevelRow],
    perfect: bool,
    bonuses: &[i64],
    base: Option<i64>,
    fixed: i64,
) -> Value {
    let level = property.field_i64("level").unwrap_or(1);
    let max_level = property.field_i64("maxLevel")
        .unwrap_or(i64::MAX);
    let next_req = rows
        .iter()
        .find(|row| row.level == level + 1)
        .map(|row| row.exp)
        .unwrap_or(10);
    let basic = base.unwrap_or(next_req + if perfect { 3 } else { 0 });
    let gained = super::buffs::experience(basic, bonuses.iter().copied()).saturating_add(fixed);
    let before_exp = property.field_i64("exp").unwrap_or(0);
    let mut gain = LevelRow::default();
    let (after, exp) = advance_levels(rows, level, max_level, before_exp.saturating_add(gained), |row| {
        gain.population_up += row.population_up;
        gain.squad_capacity_up += row.squad_capacity_up;
        gain.max_hp_up += row.max_hp_up;
    });
    if let Some(fields) = property.as_object_mut() {
        for (key, delta) in [("exp", exp - before_exp), ("level", after - level)] {
            if delta != 0 {
                let value = fields.field_i64(key).unwrap_or(0) + delta;
                fields.insert(key.into(), json!(value));
            }
        }
    }
    gain.apply_stats(property, |base, delta| base + delta);
    json!({
        "damage": 0,
        "hp": 0,
        "shield": 0,
        "exp": gained,
        "populationMax": gain.population_up,
        "squadCapacity": gain.squad_capacity_up,
        "maxHpUp": gain.max_hp_up,
    })
}

pub(super) fn player_level_table(detail: &Record<'_>) -> Vec<LevelRow> {
    let consts = some_or!(detail.table("DetailConst"), return Vec::new());
    let mut out: Vec<_> = consts.records("PlayerLevelTable").filter_map(|entry| {
        let value = entry.table("Value")?;
        Some(LevelRow {
            level: entry.i64("Key")?,
            exp: value.i64_or_zero("Exp"),
            population_up: value.i64_or_zero("PopulationUp"),
            squad_capacity_up: value.i64_or_zero("SquadCapacityUp"),
            max_hp_up: value.i64_or_zero("MaxHpUp"),
        })
    }).collect();
    out.sort_by_key(|row| row.level);
    out
}

/// Only a missing authored stage uses the configured local candidate pool; the visited node keeps the result.
fn pick_battle_stage(
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    node_type: i64,
    selection_seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<String> {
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
    RuleError::reject_if(pool.is_empty(), "该节点没有可用的战斗关卡")?;
    let mut rng = SeededRng::new(selection_seed);
    let kind = match kind {
        "b" => PoolKind::StageBoss,
        "e" => PoolKind::StageElite,
        _ => PoolKind::StageNormal,
    };
    let index = pool_index(&mut rng, &pool, pool_config, kind)
        .or_bad_request("该战斗关卡池没有启用的候选")?;
    Ok(pool[index].clone())
}

/// 官服使用 UUID，客户端将其视为不透明字符串。这里按时间、主题、层与坐标生成。
pub(super) fn battle_id_for(now: i64, theme: &str, zone: i64, x: i64, y: i64) -> String {
    let high = seed(now, theme, &format!("battleId|{zone}|{x}|{y}"));
    let low = seed(now, theme, &format!("battleId2|{zone}|{x}|{y}"));
    let hex = format!("{high:016x}{low:016x}");
    format!("{}-{}-11ee-ae17-{}", &hex[0..8], &hex[8..12], &hex[20..32])
}
