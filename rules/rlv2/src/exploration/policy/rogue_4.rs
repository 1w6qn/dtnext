use super::*;

pub(super) const RULES: ExplorationRules = ExplorationRules {
    first: FirstFloorRules { prepare: prepare_first, after_install: after_first, ..FirstFloorRules::BASE },
    later: NextFloorRules {
        before_leave, prepare_columns, after_columns, count_passed_on_leaving: true, ..NextFloorRules::BASE
    },
    map: &map::TRAVEL_COLUMNS,
    movement: MovementRules {
        duel_is_battle: false, check_move, commit_move, debit_key,
        vertical_key_surcharge: |pkg, run| difficulty_effects::current(pkg, run).count("route.verticalCost"),
        reroll: Some(reroll), ..MovementRules::BASE
    },
    node: NodeRules { enter, custom_event, scene: scene_id, filter_scene, after_save, ..NodeRules::BASE },
    portal: PortalRules { hidden_destination, after_hidden, ..PortalRules::BASE },
    ..ExplorationRules::BASE
};
fn configure_floor(
    cols: &crate::map::ColumnMaps,
    state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, map: &mut Value, seed: u64,
) {
    rogue_4_story::configure_floor(state, pkg, current, zone, map);
    let map_zone = &mut map["zones"][zone.to_string()];
    rogue_4_challenge::configure_floor(cols, pkg, current, zone, map_zone, seed);
    rogue_4_refresh::project(state, pkg, current, map_zone);
}
fn prepare_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    if !f.retained {
        configure_floor(&crate::catalog::loaded(f.pkg)?.columns, f.state, f.pkg, f.current, 1, f.map, f.seed);
    }
    rogue_4_mechanics::on_floor(f.state, f.pkg, f.current, f.player, 1, f.now)?;
    *f.module = f.current["module"].take();
    f.state.save_part("inventory", f.current["inventory"].take())?;
    Ok(())
}
fn after_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
    rogue_4_challenge::update(f.state, f.pkg)
}
fn before_leave(
    state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>, current: &mut Value,
    player: &mut Value, zone: i64, index: &str, now: i64,
) -> RuleResult<BeforeZoneFlow> {
    if let Some(pushes) = rogue_4_rescue::enter_after_node(state, pkg, detail, current, player, zone, index, now)? {
        return Ok(BeforeZoneFlow { redirected: true, pushes });
    }
    let pushes = rogue_4_era::on_node_leave(state, pkg, current, zone, index, true)?;
    Ok(BeforeZoneFlow { redirected: false, pushes })
}
fn prepare_columns(f: &mut NextFloor<'_, '_, '_>, generated: &mut Value, _: Option<&mut Value>) -> RuleResult {
    let zone = f.entry.next_zone;
    if !f.entry.retained {
        configure_floor(&crate::catalog::loaded(f.pkg)?.columns, f.state, f.pkg, f.current, zone, generated, f.seed);
    }
    rogue_4_mechanics::on_floor(f.state, f.pkg, f.current, f.player, zone, f.now)?;
    expedition::prepare_deferred_return(f.state, f.pkg, f.current)?;
    f.state.save_part("inventory", &f.current["inventory"])?;
    Ok(())
}
fn after_columns(f: &mut NextFloor<'_, '_, '_>) -> RuleResult {
    rogue_4_relics::project_layers(f.pkg, f.detail, f.current, f.player);
    if f.entry.retained || f.entry.recalled || f.entry.replacing_source || f.source_zone == f.entry.next_zone {
        return Ok(());
    }
    let key = f.entry.next_zone.to_string();
    let Some(zone) = f.current["map"]["zones"][&key].field_str("id") else { return Ok(()) };
    let effects = difficulty_effects::current(f.pkg, f.current);
    for (pool, count) in effects.floor_reward_pools(zone) {
        // The package supplies the first-entry category and count, not the
        // selection weights or exclusion rules for this draw.
        let path = ["rlv2", "run", "deferredSarkazFloorRewards", zone, pool];
        if crate::ext::ext_get(f.state, &path).is_none() {
            crate::ext::ext_set(f.state, &path, json!({"count":count}))?;
        }
    }
    Ok(())
}

pub(crate) fn rogue_4_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
    Some(rogue_4_story::next_floor(current, zone))
}
fn check_move(current: &Value) -> RuleResult {
    rogue_4_mechanics::check_move(current)?;
    RuleError::reject_if(current["troop"]["hasExpeditionReturn"] == true, "请先确认派遣队员归来")
}
fn commit_move(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, plan: &LandingPlan,
    key_spent: bool, scene: bool, now: i64,
) -> RuleResult {
    rogue_4_mechanics::move_cost(state, current);
    if key_spent {
        run_counter_add(state, &["sarkaz", "openRoad"], 1);
    }
    if scene {
        rogue_4_upgrade::on_enter(state, pkg, current, plan.kind, now)?;
    }
    Ok(())
}
fn debit_key(_: &Package, current: &mut Value, id: &str, count: i64) -> RuleResult<Option<Option<RouteKeySpend>>> {
    if id != rogue_4_mechanics::IDEA {
        return Ok(None);
    }
    rogue_4_mechanics::consume_item(current, id, count)?;
    // Idea updates the module. Keep the same public spending receipt and save order.
    Ok(Some(Some(RouteKeySpend::Vision)))
}

fn reroll(state: &mut PlayerState, pkg: &Package, _: i64, index: &str, theme: &str) -> RuleResult<bool> {
    RunTxn::decide(state, |candidate| {
        reroll_candidate(candidate, pkg, index, theme).map(|changed| {
            if changed { Decision::Commit(true) } else { Decision::Unchanged(false) }
        })
    })
}

fn reroll_stage(
    cols: &crate::map::ColumnMaps, detail: &Record<'_>, floor: i64, include_adjacent: bool,
    ty: i64, rng: &mut SeededRng,
) -> Option<String> {
    if ty == EV_BATTLE_SHOP {
        return map::shop_stage(cols, detail, "rogue_4", floor);
    }
    let pool = map::rogue_4_battle_pool(detail, floor, ty, include_adjacent);
    if pool.is_empty() {
        None
    } else {
        Some(pool[rng_below(rng, pool.len())].clone())
    }
}

fn reroll_candidate(
    state: &mut PlayerState, pkg: &Package, node_index: &str, theme: &str,
) -> RuleResult<bool> {
    let detail = some_or!(pkg.rogue_detail(theme), return Ok(false));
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
    let base = i64::from(rogue_4_challenge::id(&current) != Some(5));
    let max_count = base + rogue_4_mechanics::buff_amount(pkg, &current, "add_node_refresh_count", "count");
    if used_count >= max_count {
        return Ok(false);
    }
    let shop = (current_type != EV_BATTLE_SHOP)
        .then(|| rogue_4_refresh::forced_shop(state, pkg, &current, zone_id)).flatten();
    let cost = shop.unwrap_or_else(|| rogue_4_refresh::cost(pkg, &current, used_count));
    let cost_item_id = detail
        .table("GameConst")
        .and_then(|consts| consts.nonempty_str("RefreshNodeItemId"))
        .or_internal("缺少节点刷新消耗物品配置")?
        .to_owned();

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

    let mut rng = SeededRng::new(crate::random::keyed(
        state, &current, theme,
        &format!("reroll-node|{zone_id}|{node_index}|{used_count}"),
    ));
    let Some(mut next_type) = shop.map(|_| EV_BATTLE_SHOP)
        .or_else(|| rogue_4_story::forced_reroll(&current, zone_id))
        .or_else(|| rogue_4_refresh::pick(state, pkg, &detail, &current, zone_id, current_type, &mut rng))
    else {
        return Ok(false);
    };
    let mut floor = rogue_4_story::stage_pool_floor(&current, zone);
    let hidden = zone_id.starts_with("zone_portal_normal_") || zone_id.starts_with("zone_portal_revival_");
    if hidden {
        floor = rogue_4_challenge::hidden_stage_floor(&current, floor);
    }
    let adjacent = hidden || matches!(zone_id, "zone_portal_end_1" | "zone_portal_end_2");
    let columns = &crate::catalog::loaded(pkg)?.columns;
    let mut next_stage = reroll_stage(columns, &detail, floor, adjacent, next_type, &mut rng);
    if matches!(next_type, 1 | 2) && next_stage.is_none() && current_type != 1 {
        next_type = 1;
        next_stage = reroll_stage(columns, &detail, floor, adjacent, next_type, &mut rng);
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
            refresh.insert("cost".into(), json!(rogue_4_refresh::cost(pkg, &current, used_count + 1)));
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
    let mut current = rogue_4_mechanics::current(state)?;
    if shop.is_some() {
        rogue_4_refresh::mark_shop_used(state, zone_id)?;
    }
    if shop.is_some() || (next_type == EV_REST && rogue_4_upgrade::unlocked(&current, "REST", "node_update_5")) {
        rogue_4_refresh::refresh_projection(state, pkg, &mut current);
        state.save_part("map", current["map"].take())?;
    }
    state.set_i64(&["rlv2", "current", "module", "fragment", "totalWeight"], rogue_4_mechanics::total_weight(&current))?;
    Ok(true)
}

/// 战斗节点走 moveAndBattleStart，普通移动不能触发战斗。

fn enter(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    rogue_4_mechanics::on_node(v.state, v.pkg, v.detail, v.current, v.landing.kind, v.now, v.index)?;
    if v.first_visit() {
        let node = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind);
        crate::exploration::development::grant_node_growth(v.state, v.pkg, v.detail, v.current, node, v.now)?;
    }
    Ok(())
}
fn custom_event(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<Value>> {
    if v.landing.kind != rogue_4_mechanics::EV_ALCHEMY {
        return Ok(None);
    }
    let mut event = rogue_4_mechanics::open_alchemy(v.current, v.index);
    event["content"]["alchemy"]["isEnd"] = json!(v.landing.node["zone_end"].as_bool().unwrap_or(false));
    if rogue_4_era::alchemy_blocked(v.state, v.current, v.index) {
        event["content"]["alchemy"]["canAlchemy"] = json!(false);
        crate::ext::ext_set(
            v.state, &["rlv2", "run", "sarkaz", "philosophyBlocked"], event["index"].clone(),
        )?;
    }
    Ok(Some(event))
}
fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
    Ok(rogue_4_story::scene(v.state, v.current, &v.landing.node, v.landing.zone, &v.landing.index)
        .map(str::to_owned))
}
fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
    rogue_4_story::filter_options(v.state, v.current, scene);
    if v.landing.kind == EV_WISH {
        rogue_4_wish::configure(v.state, v.pkg, v.detail, v.current, &v.current["player"], scene, v.index)?;
    }
    Ok(())
}
fn after_save(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
    rogue_4_challenge::update(v.state, v.pkg)?;
    for section in ["inventory", "troop"] {
        if v.state.get(&["rlv2", "current", section]).as_ref() != v.current.get(section) {
            v.state.set_value(&["rlv2", "current", section], &v.current[section])?;
        }
    }
    Ok(())
}

fn after_hidden(_: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value) -> RuleResult {
    let detail = pkg.rogue_detail(rogue_4_mechanics::THEME).or_internal("萨卡兹内容包缺失")?;
    rogue_4_relics::project_layers(pkg, &detail, current, player);
    Ok(())
}

fn hidden_destination(choice: &str) -> Option<String> {
    let suffix = choice.strip_prefix("choice_ro4_")?;
    let (family, _) = suffix.split_once('_')?;
    let zone = match family.strip_prefix("nportal") {
        Some(index) => format!("zone_portal_normal_{index}"),
        None => match family.strip_prefix("eportal") {
            Some(index) => format!("zone_portal_end_{index}"),
            None if family == "normal8" => "zone_portal_travel_1".to_string(),
            None => return None,
        },
    };
    Some(zone)
}
