use super::*;

pub(super) const RULES: ExplorationRules = ExplorationRules {
    first: FirstFloorRules { before_player: first_mission, ..FirstFloorRules::BASE },
    movement: MovementRules { paint_fog: Some(paint_fog), ..MovementRules::BASE },
    later: NextFloorRules { after_columns, count_passed_on_leaving: true, ..NextFloorRules::BASE },
    map: &map::CASTLE,
    generation: GenerationRules { generate, finalize },
    portal: PortalRules::BASE,
    exit: ExitRules { replacement: |id| id.starts_with("portal_zone_"), ..ExitRules::BASE },
    node: NodeRules {
        enter, scene: scene_id, after_queue, before_save_player, after_stock, save_changed_inventory: true,
        ..NodeRules::BASE
    },
};

fn first_mission(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    crate::ext::ext_set_i64(f.state, &["rlv2", "run", "exploring"], 1)?;
    crate::ext::ext_set_i64(f.state, &["rlv2", "run", "items"], 0)?;
    rogue_1_opening::refresh_mission(f.state, f.pkg, f.player);
    Ok(())
}

fn after_columns(f: &mut NextFloor<'_, '_, '_>) -> RuleResult {
    if !f.entry.replacing_source {
        if !f.entry.recalled && f.source_zone != f.entry.next_zone {
            // f.player is the accepted, in-flight player. The separate
            // current snapshot can predate the just-consumed reward/choice.
            rogue_1_endings::note_archive_floor(f.state, f.pkg, f.current, f.player, f.source_zone)?;
        }
        rogue_1_battle::cross_zone(f.state, f.player)?;
        if !f.entry.recalled && !f.entry.retained && f.source_zone != f.entry.next_zone {
            record_authored_floor_gifts(f)?;
        }
        if !f.entry.retained && crate::rlv2::battle::layers::advance(f.pkg, f.current, "rogue_1", "layer_zone_in_up_elite_down", |_, buff| {
            buff.num("up_layer").map(|n| n as i64)
        }) {
            f.state.save_part("inventory", &f.current["inventory"])?;
        }
        rogue_1_opening::refresh_mission(f.state, f.pkg, f.player);
        if f.current["buff"].get("capsule").is_some_and(|capsule| !capsule.is_null()) {
            f.current["buff"]["capsule"] = Value::Null;
            f.state.set_value(&["rlv2", "current", "buff", "capsule"], Value::Null)?;
        }
    }
    Ok(())
}

fn record_authored_floor_gifts(f: &mut NextFloor<'_, '_, '_>) -> RuleResult {
    let zone_key = f.entry.next_zone.to_string();
    let Some(zone) = f.current["map"]["zones"][&zone_key].field_str("id") else {
        return Ok(());
    };
    let effects = crate::rlv2::difficulty_effects::current(f.pkg, f.current);
    for (pool, count) in effects.castle_floor_rewards(zone) {
        // The authored description supplies the trigger, category and count.
        // Do not take a random item from a guessed pool or block floor entry.
        let path = ["rlv2", "run", "deferredCastleFloorRewards", zone, pool];
        if crate::ext::ext_get(f.state, &path).is_none() {
            crate::ext::ext_set(f.state, &path, json!({"count":count}))?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn rogue_1_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
    (!(zone >= 6 || zone == 5 && !rogue_1_endings::continues(current))).then(|| zone + 1)
}
fn generate(f: &mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>> {
    let current = f.state.get(&["rlv2", "current"]).or_internal("古堡对局状态缺失")?;
    let detail = f.pkg.rogue_detail(f.theme).or_internal("古堡内容包缺失")?;
    let grade = current["game"]["equivalentGrade"].i64_or_zero();
    let predefined = current["game"]["predefined"].as_str();
    let map = map::generate_rogue_1_zone(&detail, f.zone, f.seed, Some(f.config), grade, predefined, f.replacing)?;
    Ok(Some(GeneratedFloor { map, truth: None, fixed: false }))
}
fn finalize(f: &mut MapDraft<'_>, generated: &mut GeneratedFloor) -> RuleResult {
    let current = f.state.get(&["rlv2", "current"]).or_internal("古堡对局状态缺失")?;
    rogue_1_endings::set_floor_boss(f.pkg, &current, &mut generated.map, f.zone)?;
    generated.truth = map::mask_rogue_1_zone(&mut generated.map, f.zone);
    Ok(())
}

fn enter(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    rogue_1_battle::start_carnival(v.state, v.current, v.landing.zone, &v.landing.index, v.landing.kind)?;
    if let Some(kind) = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind) {
        crate::rlv2::battle::layers::advance(v.pkg, v.current, "rogue_1", "layer_node_in", |_, buff| {
            (buff.label_value("node") == Some(kind)).then_some(1)
        });
    }
    let first_visit = v.first_visit();
    rogue_1_battle::node_enter(
        v.state, v.pkg, v.detail, v.current, v.landing.zone, v.landing.kind, first_visit, v.now, v.index,
    )
}
fn after_queue(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    rogue_1_battle::grant_scarlet_rest_ticket(
        v.state, v.pkg, v.detail, v.current, v.landing.kind, v.now, &format!("e_{}", v.index),
    )
}
fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
    let scene = rogue_1_endings::scene(v.state, v.pkg, v.current, v.landing.zone, v.landing.kind, &v.landing.index, v.pool)?;
    Ok(scene.map(str::to_owned))
}
fn before_save_player(v: &mut NodeVisit<'_, '_, '_>, player: &mut Value) -> RuleResult {
    rogue_1_endings::note_archive_landing(v.state, v.pkg, v.current, v.landing.kind)?;
    monthly::visit_node(v.state, v.pkg, v.landing.kind);
    rogue_1_opening::refresh_mission(v.state, v.pkg, player);
    Ok(())
}
fn after_stock(v: &mut NodeVisit<'_, '_, '_>, shop: &mut Value) -> RuleResult {
    trader::open_rogue_1_bank(v.state, v.pkg, v.current, v.detail, shop, v.now, v.index)?;
    rogue_1_battle::enter_shop(v.state, v.pkg, v.current, v.detail, shop, v.now, v.index)
}

fn paint_fog(zone: &mut Value, truth: &Value) -> bool {
    let position = zone["nodes"].object_values().filter(|node| node.get("fts").is_some())
        .max_by_key(|node| (node["fts"].i64_or_zero(), node_pos_x(node)))
        .and_then(|node| node.get("pos")).cloned();
    map::refresh_rogue_1_fog(zone, truth, position.as_ref())
}
