use super::*;

pub(super) const RULES: ExplorationRules = ExplorationRules {
    first: FirstFloorRules { after_install: after_first, ..FirstFloorRules::BASE },
    later: NextFloorRules { prepare_columns, continuation, ..NextFloorRules::BASE },
    map: &map::GARDEN,
    generation: GenerationRules { generate, ..GenerationRules::BASE },
    movement: MovementRules {
        duel_is_battle: false, reroll: Some(|state, pkg, _, index, _| rogue_5_copper::reroll_node(state, pkg, index)),
        vertical, ..MovementRules::BASE
    },
    node: NodeRules { enter, shop: shop_override, scene: scene_id, filter_scene, after_save,
        save_changed_inventory: true, ..NodeRules::BASE },
    portal: PortalRules {
        blocked_return: "请先完成岁兽残识当前节点", after_special,
        branch: Some(BranchRules {
            contains: portal::is_sky_zone, origin: portal::sky_origin_zone,
            scene: portal::sky_scene, visit: portal::visit_sky,
        }),
        ..PortalRules::BASE
    },
    ..ExplorationRules::BASE
};
fn after_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    let detail = f.pkg.rogue_detail("rogue_5").or_internal("界园内容包缺失")?;
    let mut current = common::require_current(f.state)?;
    run_counter_add(f.state, &["enteredZones", "zone_1"], 1);
    let event = rogue_5_copper::enter_floor(f.state, f.pkg, &mut current, f.now, 1)?;
    let mut pending = PendingQueue::default();
    pending.extend([event]);
    pending.install(&mut current["player"]);
    current["player"]["state"] = json!("PENDING");
    f.state.save_part("player", current["player"].take())?;
    f.state.save_part("module", current["module"].take())?;
    recruit::reward_stashed_recruit_on_floor(f.state, f.pkg, &detail, &mut current, 1, f.now)?;
    f.state.save_part("inventory", current["inventory"].take())?;
    Ok(())
}
fn prepare_columns(f: &mut NextFloor<'_, '_, '_>, generated: &mut Value, _: Option<&mut Value>) -> RuleResult {
    let next_zone = f.entry.next_zone;
    if !f.entry.retained {
        rogue_5_mechanics::prepare_floor(f.current, generated, next_zone);
    }
    rogue_5_mechanics::on_new_floor(f.state, f.pkg, f.current, f.player, next_zone, f.now)?;
    run_counter_add(f.state, &["passedZones"], 1);
    run_counter_add(f.state, &["enteredZones", &format!("zone_{next_zone}")], 1);
    Ok(())
}
fn continuation(f: &mut NextFloor<'_, '_, '_>) -> RuleResult<FloorContinuation> {
    let zone = f.entry.next_zone;
    recruit::reward_stashed_recruit_on_floor(f.state, f.pkg, f.detail, f.current, zone, f.now)?;
    let event = rogue_5_copper::enter_floor(f.state, f.pkg, f.current, f.now, zone)?;
    Ok(FloorContinuation { events: vec![event], pushes: Vec::new() })
}

pub(in crate::rlv2) fn rogue_5_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
    Some(rogue_5_mechanics::next_floor(current, zone))
}
fn generate(f: &mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>> {
    let options = rogue_5_mechanics::floor_options(f.state, f.pkg);
    let (map, truth) = map::generate_garden_zone(f.pkg, f.theme, f.zone, f.seed, Some(f.config), options)?;
    Ok(Some(GeneratedFloor { map, truth, fixed: false }))
}
fn vertical(pkg: &Package, current: &Value) -> bool {
    rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("MOVE_ADD_VERTICAL_PATH")
    })
}

fn enter(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    crate::rlv2::rogue_5_combat::wrath_on_nonbattle_entry(v.pkg, v.current, v.now, v.index);
    rogue_5_mechanics::on_enter(v.state, v.pkg, v.current, v.landing.zone, v.landing.kind)?;
    if v.first_visit() {
        rogue_5_copper::grant_nonbattle_rewards(v.state, v.pkg, v.detail, v.current, v.now)?;
        rogue_5_copper::agent::grant_node_rewards(
            v.state, v.pkg, v.detail, v.current, v.landing.zone, &v.landing.index, v.landing.kind, v.index, v.now,
        )?;
        if !portal::is_sky_zone(v.current, v.landing.zone) {
            let node = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind);
            super::super::development::grant_node_growth(v.state, v.pkg, v.detail, v.current, node, v.now)?;
        }
    }
    Ok(())
}
fn shop_override(v: &mut NodeVisit<'_, '_, '_>, _: bool) -> RuleResult<Option<Value>> {
    let (zone, node) = (&v.landing.zone_key, &v.landing.index);
    if !rogue_5_mechanics::is_sky_shop(v.current, zone, node) {
        return Ok(None);
    }
    let shop = rogue_5_mechanics::sky_shop(v.state, v.pkg, v.current, v.detail, zone, node, v.now)?;
    rogue_5_mechanics::project_sky_shelf(v.current, zone, node, &shop);
    Ok(Some(shop))
}
fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
    Ok(rogue_5_mechanics::scene(v.state, v.current, v.landing.zone, &v.landing.index, v.landing.kind).map(str::to_owned))
}
fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
    rogue_5_mechanics::filter_scene(v.state, v.pkg, v.current, scene);
    v.project_scene_cursor();
    rogue_5_copper::agent::add_entry(v.pkg, v.detail, v.current, &v.current["player"], scene)?;
    rogue_5_copper::divine_project_options(v.state, v.pkg, v.detail, v.current, &v.current["player"], scene, v.pool);
    Ok(())
}
fn after_save(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    if v.current["map"]["zones"][&v.landing.zone_key]["type"].as_str() != Some("SP") {
        monthly::visit_node(v.state, v.pkg, v.landing.kind);
    }
    training::nonbattle_node(v.state, v.current, v.landing.zone, &v.landing.index, v.landing.kind)?;
    rogue_5_progress::update_challenge(v.state, v.pkg)
}

fn after_special(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, current: &mut Value, player: &mut Value,
) -> RuleResult {
    let detail = pkg.rogue_detail("rogue_5").or_internal("界园内容包缺失")?;
    let advance = choice::advance_after_sky_return(state, pkg, now, &detail, current, player, "sky-return")?;
    player["state"] = json!(advance.next_state);
    let mut pending = PendingQueue::default();
    pending.extend(advance.events);
    pending.install(player);
    Ok(())
}
