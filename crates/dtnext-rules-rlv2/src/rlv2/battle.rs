use dtnext_rules_core::prelude::*;
use super::exploration::{LandingIntent, LandingPlan, RouteKeySpend, node_position_is, plan_landing};
use super::*;
use super::map::stage_pool;
use super::runtime::{RunTxn, pending::PendingQueue};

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
    RunTxn::apply(state, |candidate| {
        let id = start_battle_at_node(candidate, pkg, now, to)?;
        hooks.before_moved_squad(candidate, pkg, squad)?;
        record_battle_squad(candidate, squad)?;
        hooks.after_moved_squad(candidate, pkg, squad)?;
        Ok(id)
    })
}

pub(super) fn record_battle_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    let troop = state.object_row(&["rlv2", "current", "troop", "chars"]);
    let members: Vec<_> = squad["slots"].array_items().filter_map(|slot| {
        let inst = &slot["charInstId"];
        let id = inst.as_i64().or_else(|| inst.as_str()?.parse().ok())?;
        let char = troop?.member(&id.to_string())?;
        let mut member = json!({
            "charId": char.get_str("charId")?,
            "phase": char.get_i64("upgradePhase").unwrap_or(0),
        });
        if let Some(form) = char.get_str("currentTmpl").filter(|s| !s.is_empty()) {
            member["currentTmpl"] = json!(form);
        }
        Some(member)
    }).collect();
    crate::ext::ext_set(state, &["rlv2", "battle", "squadChars"], Value::Array(members))?;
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
                x,
                y,
                ty,
                now,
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
                state.save_present(&current, &["module"])?;
            }
            RouteKeySpend::Consumable(count) => {
                hooks.spent_route_item(pkg, *count, &current, &mut player);
                state.save_present(&current, &["inventory"])?;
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
    let fight = setup::Start { id: &battle_id, stage: &stage_id, zone, node: node_index, x, y, now };
    {
        let mut phase = MovePhase {
            state, pkg, detail: &detail, current: &mut current, player: &mut player, map: &mut map,
            fight: &fight, kind: node_type, event_index, key_edge, sky: sky_zone, sky_battle,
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
        let mut pending = PendingQueue::from_player(phase.player);
        pending.extend([loadout.moved(event_index)]);
        pending.install(phase.player);
        hooks.moved_ready(&mut phase)?;
    }
    current["player"] = player;
    current["map"] = map;
    state.save_present(&current, &["player", "map"])?;
    state.save_changed(&current, "module", &cost.module_before_visit)?;
    fight.save(state, None)?;
    super::monthly::dungeon_entered(state, pkg, &current, zone, now)?;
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
    RunTxn::apply(state, |candidate| {
        let theme = current_theme(candidate).unwrap_or_default();
        let hooks = BattleRules::for_theme(&theme).start;
        hooks.validate_squad(candidate, squad)?;
        let id = start_queued_battle_inner(candidate, pkg, now, stage_id, squad)?;
        hooks.queued_squad(candidate, pkg, squad)?;
        record_battle_squad(candidate, squad)?;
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
    let (event_index, queued) = pending.find_kind("BATTLE").or_bad_request("当前没有待启动的战斗事件")?;
    RuleError::reject_if(event_index != 0, "当前还有未处理的事件")?;
    let queued_id = queued.field_str("index");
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
    let mut map = state.run_part("map").or_bad_request("当前没有地图")?;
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
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    let battle = pending.events_mut()[event_index]
        .get_mut("content")
        .and_then(|content| content.get_mut("battle"))
        .and_then(Value::as_object_mut).or_bad_request("战斗事件数据无效")?;
    battle.insert("state".to_string(), json!(1));
    let fight = setup::Start { id: &battle_id, stage: &stage, zone, node: &node_index, x, y, now };
    {
        let mut phase = QueuePhase { state, pkg, detail: &detail, player: &mut player, map: &map, fight: &fight, theme: &theme };
        hooks.queued_authored(&mut phase, battle)?;
        setup::Loadout::complete_queued(battle, || super::training_effects::battle_runes(phase.state, pkg, &theme, zone));
        hooks.queued_after_defaults(&mut phase, battle)?;
        pending.install(phase.player);
        hooks.queued_ready(&mut phase, event_index)?;
    }
    state.save_part("player", player)?;
    if stage_missing {
        state.save_part("map", map)?;
    }
    fight.save(state, Some(marker.hunt))?;
    hooks.after_queue_save(state, pkg, &stage, squad, marker)?;
    if state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("MONTH_TEAM") {
        let entered = common::require_current(state)?;
        super::monthly::dungeon_entered(state, pkg, &entered, zone, now)?;
    }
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
    RunTxn::apply(state, |candidate| {
        let theme = common::require_theme(candidate)?;
        let rules = BattleRules::for_theme(&theme);
        let result = battle_finish_inner(candidate, pkg, now, outcome, &theme, rules)?;
        rules.finish.after_action(candidate, pkg)?;
        Ok(result)
    })
}

fn battle_finish_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    outcome: &BattleOutcome,
    theme: &str,
    rules: &BattleRules,
) -> RuleResult<BattleFinishOutcome> {
    let mut player = common::require_player(state)?;
    RuleError::reject_if(player.field_str("state") != Some("PENDING"), "当前没有进行中的集成战略战斗")?;
    let started = PendingQueue::view(&player).iter()
        .find(|event| event.field_str("type") == Some("BATTLE"))
        .cloned().or_bad_request("当前没有进行中的集成战略战斗")?;
    let battle_event = started["index"].as_str();
    let snapshot = crate::ext::ext_get(state, &["rlv2", "battle"]).or_bad_request("战斗上下文已丢失")?;
    let zone = snapshot.field_i64("zone").unwrap_or(0);
    let node_index = snapshot.field_str("node").unwrap_or_default();
    let node = state.get(&["rlv2", "current", "map", "zones", &zone.to_string(), "nodes", node_index]);
    let kind = node.as_ref().and_then(|node| node.field_i64("type")).unwrap_or(0);
    let zone_end = node.as_ref().and_then(|node| node.field_bool("zone_end")).unwrap_or(false);
    let stage = snapshot.field_str("stage").unwrap_or_default();
    let hunt = snapshot.field_bool("hunt") == Some(true);
    let hunt_boss = snapshot.field_bool("huntBoss") == Some(true);
    // Battle counts do not follow map arrival counts. A roaming hunt is not a clear.
    let battle_slot = if hunt && !hunt_boss { None }
        else if kind & 4 != 0 { Some("boss") }
        else if kind & 2 != 0 { Some("elite") }
        else if kind & 1 != 0 { Some("normal") } else { None };
    let battle = FinishInput {
        theme, snapshot: &snapshot, started: &started, event: battle_event, outcome, stage,
        node_index, node: node.as_ref(), kind, zone, zone_end, hunt, hunt_boss, battle_slot, now,
    };
    let hooks = rules.finish;
    let mut resolved = Resolution::new(hooks.describe(state, pkg, &battle)?, outcome);
    let mut push_messages = Vec::new();
    let mut phase = BattlePhase { state, pkg, battle: &battle, player: &mut player, pushes: &mut push_messages };
    hooks.early_damage(&mut phase, &mut resolved)?;
    if hooks.counts_attempt() { battle.record_battle_type(phase.state); }
    run_counter_add(phase.state, &["killEnemy"], outcome.kill_cnt);
    let event_index = next_event_index(phase.state)?;
    if hooks.after_attempt(&mut phase, &mut resolved)? {
        return Ok(BattleFinishOutcome { victory: false, final_battle: false, push_messages });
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
    let pending = phase.player["pending"].as_array_mut().or_internal("战斗结算时待办队列缺失")?;
    let started = pending.iter_mut().find(|event| {
        event["type"].as_str() == Some("BATTLE") && event["index"].as_str() == battle_event
    }).or_internal("战斗结算时待办事件缺失")?;
    *started = event;
    phase.player["state"] = json!("PENDING");
    hooks.before_player_save(&mut phase, &resolved)?;

    state.save_part("player", player)?;
    super::collection::battle_finished(state, pkg, now, &snapshot, outcome, resolved.victory, perfect)?;
    if has_reward { hooks.after_reward_commit(state, pkg)?; }
    crate::ext::ext_remove(state, &["rlv2", "battle"])?;
    Ok(BattleFinishOutcome { victory: resolved.victory, final_battle: resolved.verdict.final_battle, push_messages })
}

fn build_reward_event(
    p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, rules: &BattleRules, perfect: bool, seq: i64,
) -> RuleResult<Value> {
    let b = p.battle;
    rules.finish.prepare_award(b, r)?;
    let detail = common::theme_detail(p.pkg, b.theme)?;
    let hooks = rules.rewards;
    // 判定和救援可修改藏品、模块及地图。发奖从这些效果提交后的同一份对局开始。
    let current = common::require_current(p.state)?;
    let before_level = p.player["property"]["level"].as_i64().unwrap_or(1);
    let mut award = rewards::RewardPhase {
        state: p.state, pkg: p.pkg, battle: b, result: r, player: p.player, pushes: p.pushes,
        current, before_level, perfect, detail: &detail, groups: Vec::new(),
    };
    let mut property = award.player.get_mut("property").map(Value::take).unwrap_or_else(|| json!({}));
    let mut earn = if r.victory || hooks.draws_earn_experience() && r.verdict.special.is_draw(b.outcome) {
        let rows = hooks.level_rows(&award)?;
        let xp = hooks.experience(&mut award)?;
        let earn = apply_battle_exp(&mut property, &rows, perfect, &xp.bonuses, xp.base);
        hooks.record_gain(&mut award, &property, &earn)?;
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
    hooks.apply_gain(&mut award, &mut property, &mut earn)?;
    award.player["property"] = property;
    hooks.reward_effects(&mut award, &mut earn)?;
    if rules.finish.record_trace() {
        record_step_battle(
            award.state, award.player, b.snapshot, r.victory, perfect, r.damage.hp, earn["exp"].as_i64(),
            b.outcome, None,
        )?;
    }
    let reward = award.event(hooks, seq, earn)?;
    rules.finish.reward_ready(p);
    Ok(reward)
}

fn build_terminal_event(
    p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, hooks: &dyn FinishRules, perfect: bool, seq: i64,
) -> RuleResult<Value> {
    p.state.set_value(&["rlv2", "current", "player", "property"], &p.player["property"])?;
    if r.victory {
        if let Some(ending) = r.verdict.ending.as_deref() {
            p.player["toEnding"] = json!(ending);
            p.state.set_value(&["rlv2", "current", "player", "toEnding"], json!(ending))?;
            hooks.ending_verified(p, ending)?;
        }
    }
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
    let summary = super::settle::build_summary(p.state, p.pkg, p.battle.now, i64::from(r.victory))?;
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
    let gained = super::buffs::experience(basic, bonuses.iter().copied());
    let before_exp = property.field_i64("exp").unwrap_or(0);
    let mut gain = LevelRow::default();
    let (after, exp) = advance_levels(rows, level, max_level, before_exp + gained, |row| {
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

pub(super) fn player_level_table(detail: &Record<'_>) -> RuleResult<Vec<LevelRow>> {
    let levels = detail.table("DetailConst").and_then(|data| data.list("PlayerLevelTable"))
        .or_internal("缺少当前主题的指挥等级表")?;
    level_rows(levels)
}

pub(super) fn level_rows(levels: dtnext_data::List<'_>) -> RuleResult<Vec<LevelRow>> {
    RuleError::internal_if(levels.is_empty(), "指挥等级表为空")?;
    let mut out = Vec::with_capacity(levels.len());
    for i in 0..levels.len() {
        let entry = levels.table(i).or_internal("指挥等级配置无效")?;
        let value = entry.table("Value").or_internal("缺少指挥等级配置")?;
        out.push(LevelRow {
            level: entry.require_i64("Key")?,
            exp: value.require_i64("Exp")?,
            population_up: value.require_i64("PopulationUp")?,
            squad_capacity_up: value.require_i64("SquadCapacityUp")?,
            max_hp_up: value.require_i64("MaxHpUp")?,
        });
    }
    out.sort_by_key(|row| row.level);
    Ok(out)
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
    let rng_seed = seed(now, theme, &format!("battle-stage|{zone}|{x}|{y}"));
    let mut rng = SeededRng::new(rng_seed);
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
