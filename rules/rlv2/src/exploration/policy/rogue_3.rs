use super::*;

pub(super) const RULES: ExplorationRules = ExplorationRules {
    first: FirstFloorRules { prepare: prepare_first, after_install: after_first, predict: true, ..FirstFloorRules::BASE },
    later: NextFloorRules { prepare_columns, continuation, ..NextFloorRules::BASE },
    map: &map::FOGGED_COLUMNS,
    generation: GenerationRules { generate, ..GenerationRules::BASE },
    movement: MovementRules {
        reveal_before_entry: true, debit_key, after_column_move: rogue_3_modes::refresh_investigation_tasks,
        unvisited_visibility, project_revealed, ..MovementRules::BASE
    },
    exit: ExitRules { traced_return: |state| run_counter_add(state, &["passedZones"], 1), ..ExitRules::BASE },
    node: NodeRules {
        enter, scene: scene_id, filter_scene, after_queue, after_projection, before_save_player,
        rest_heal: true, ..NodeRules::BASE
    },
    ..ExplorationRules::BASE
};
fn prepare_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    f.current["player"] = f.player.take();
    rogue_3_chaos::enter_zone(f.state, f.current, f.pkg, 1)?;
    rogue_3_progress::enter_zone(f.state, f.pkg, f.current, 1);
    rogue_3_chaos::record_changes(f.state, f.pkg, f.current, f.now)?;
    *f.player = f.current["player"].take();
    *f.module = f.current["module"].take();
    Ok(())
}
fn after_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    rogue_3_modes::refresh_investigation_tasks(f.state, f.pkg)
}
fn prepare_columns(f: &mut NextFloor<'_, '_, '_>, generated: &mut Value, mut truth: Option<&mut Value>) -> RuleResult {
    if !f.entry.retained {
        rogue_3_story::prepare_floor(
            f.state, f.pkg, f.detail, f.current, generated, truth.as_deref_mut(), f.entry.next_zone, f.now, f.seed,
        )?;
        if difficulty_effects::current(f.pkg, f.current).alternate_boss_since()
            .is_some_and(|since| f.now >= since)
        {
            // The replacement's enrolment is read by the difficulty resolver.
            // Its authored stage pairs are a feature Buff, not a granted relic.
            if let Some(buff) = relic_buffs(f.pkg, f.theme, "rogue_3_feature_enroll2_d12") {
                let zone = f.entry.next_zone;
                if let Some(public_zone) = generated["zones"].get_mut(zone.to_string()) {
                    map::bind_boss_variants(f.detail, public_zone, truth, &buff, f.seed, zone);
                }
            }
        }
    }
    Ok(())
}
fn continuation(f: &mut NextFloor<'_, '_, '_>) -> RuleResult<FloorContinuation> {
    if let Some(id) = rogue_3_chaos::take_prediction(f.current) {
        battle_reward::gain_rogue_3_totem(f.state, f.pkg, f.current, &id, f.now)?;
    }
    let before = f.current["module"]["chaos"]["value"].i64_or_zero();
    let zone = f.entry.next_zone;
    crate::runtime::with_player(f.current, f.player, |current| -> RuleResult {
        rogue_3_chaos::enter_zone(f.state, current, f.pkg, zone)?;
        rogue_3_progress::enter_zone(f.state, f.pkg, current, zone);
        rogue_3_chaos::record_changes(f.state, f.pkg, current, f.now)?;
        rogue_3_story::prepare_expedition_return(f.state, f.pkg, current, &zone.to_string())
    })?;
    rogue_3_chaos::growth_reward(f.state, f.pkg, f.current, f.player, before);
    f.state.save_part("module", &f.current["module"])?;
    run_counter_add(f.state, &["passedZones"], 1);
    let seq = next_event_index(f.state)?;
    let event = predict_event(seq);
    Ok(FloorContinuation { events: vec![event], pushes: Vec::new() })
}

pub(crate) fn rogue_3_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
    rogue_3_story::next_floor(current, zone)
}
fn generate(f: &mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>> {
    let current = f.state.get(&["rlv2", "current"]);
    let Some(id) = current.as_ref().and_then(rogue_3_modes::investigation) else { return Ok(None); };
    let detail = f.pkg.rogue_detail(f.theme).or_internal("萨米主题配置缺失")?;
    let (map, truth) = map::generate_investigation(crate::catalog::loaded(f.pkg)?, &detail, id, f.zone, f.seed, Some(f.config), f.pool)?;
    Ok(Some(GeneratedFloor { map, truth, fixed: true }))
}
fn debit_key(pkg: &Package, current: &mut Value, id: &str, count: i64) -> RuleResult<Option<Option<RouteKeySpend>>> {
    if !id.ends_with("_vision") {
        return Ok(None);
    }
    let Some(module) = current.get("module") else { return Ok(Some(None)); };
    RuleError::reject_if(vision_value(module) < count, "钥匙不足，无法开启该路线")?;
    rogue_3_chaos::change_vision(current, pkg, -count);
    Ok(Some(Some(RouteKeySpend::Vision)))
}
fn unvisited_visibility(node: &Value) -> i64 {
    if rogue_3_totem::has_effect(node, "node_effect_B_E1_a") { 3 } else { 0 }
}

fn enter(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    if v.first_visit() {
        rogue_3_chaos::node_rewards(v.state, v.pkg, v.detail, v.current, v.landing.kind, v.landing.x, v.now, v.index)?;
    }
    Ok(())
}
fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
    Ok(rogue_3_story::scene(v.state, v.detail, v.current, &v.landing.zone_key, &v.landing.index,
        &v.landing.node, v.landing.kind))
}
fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
    rogue_3_story::filter_scene(v.state, v.current, scene);
    Ok(())
}
fn after_queue(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    if rogue_3_story::portal_variation(v.current, &v.landing.zone_key) == Some("variation_shelter") {
        let max = &mut v.current["player"]["property"]["population"]["max"];
        *max = json!(max.i64_or_zero().saturating_add(2));
    }
    Ok(())
}
fn after_projection(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    if v.landing.node["fts"].i64_or_zero() == 0
        && rogue_3_totem::grant_node_rewards(v.state, v.pkg, v.detail, v.current, &v.landing.node, v.now)?
    {
        v.state.save_present(v.current, &["inventory", "buff"])?;
    }
    Ok(())
}
fn before_save_player(v: &mut NodeVisit<'_, '_, '_>, _: &mut Value) -> RuleResult {
    monthly::visit_node(v.state, v.pkg, v.landing.kind);
    Ok(())
}

fn project_revealed(node: &mut Value, is_portal: bool, kind: i64) {
    if is_portal && kind == EV_EXPEDITION && node.get("attach").is_none() {
        node["attach"] = json!(["node_effect_B_E5_a"]);
    }
}
