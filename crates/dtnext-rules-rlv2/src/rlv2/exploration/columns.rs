//! Column-map exploration capabilities. Each theme owns its rule order.

pub(in crate::rlv2) mod rogue_1 {
    use crate::rlv2::exploration::policy::*;

    pub(in crate::rlv2) const RULES: ExplorationRules = ExplorationRules {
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
                f.state.save_part(crate::rlv2::common::RunSection::Inventory, &f.current["inventory"])?;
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
        let map = map::generate_rogue_1_zone(&crate::rlv2::catalog::loaded(f.pkg)?.columns, &detail, f.zone, f.seed, Some(f.config), grade, predefined, f.replacing)?;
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
        let draw=v.scene_seed("rogue_1","route")?;
        let scene = rogue_1_endings::scene(v.state, v.pkg, v.current, v.landing.zone, v.landing.kind, draw, v.pool)?;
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
}

pub(in crate::rlv2) mod rogue_2 {
    use crate::rlv2::exploration::policy::*;
    use crate::rlv2::{choice::dice_event_content, dice::{challenge_group, free_reroll_available, sancheck_group}};

    pub(in crate::rlv2) const RULES: ExplorationRules = ExplorationRules {
        first: FirstFloorRules {
            prepare: prepare_first, on_cursor: first_progress, ..FirstFloorRules::BASE
        },
        later: NextFloorRules {
            prepare_columns, after_columns, continuation, count_passed_on_leaving: true, ..NextFloorRules::BASE
        },
        generation: GenerationRules { generate, ..GenerationRules::BASE },
        node: NodeRules {
            scene: scene_id, before_queue, after_queue, after_reveal, before_save_player,
            withdraw: "exchange", refresh: "dice", ..NodeRules::BASE
        },
        portal: PortalRules { hidden_alias: |id| id == "zone_7", after_hidden, ..PortalRules::BASE },
        ..ExplorationRules::BASE
    };
    fn prepare_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
        rogue_2_progress::note_zone(f.state, f.current, 1)?;
        rogue_2_difficulty::grant_floor_dice(f.pkg, f.current, f.module);
        Ok(())
    }
    fn first_progress(f: &mut FirstFloor<'_, '_>) -> RuleResult {
        rogue_2_modes::progress(f.pkg, f.current, f.player, "ZONE_ENTER", "", 1);
        Ok(())
    }
    fn prepare_columns(f: &mut NextFloor<'_, '_, '_>, generated: &mut Value, _: Option<&mut Value>) -> RuleResult {
        rogue_2_archive::floor(f.state, f.pkg, f.current, f.player, f.source_zone)?;
        rogue_2_combat::cross_floor(f.state, f.current, f.player, f.source_zone)?;
        if !f.entry.retained {
            rogue_2_story::prepare_floor(f.state, f.detail, f.current, generated, f.entry.next_zone)?;
        }
        Ok(())
    }
    fn after_columns(f: &mut NextFloor<'_, '_, '_>) -> RuleResult {
        rogue_2_modes::progress(f.pkg, f.current, f.player, "ZONE_ENTER", "", f.entry.next_zone);
        Ok(())
    }
    fn continuation(f: &mut NextFloor<'_, '_, '_>) -> RuleResult<FloorContinuation> {
        if f.source_zone < 1 {
            return Ok(FloorContinuation::default());
        }
        let (state, pkg, current, player) = (&mut *f.state, f.pkg, &mut *f.current, &mut *f.player);
        let (zone, next_zone, now, detail, theme, pool) = (f.source_zone, f.entry.next_zone, f.now, f.detail, f.theme, f.pool);
        let mut events = Vec::new();
        let mut floor_pushes = Vec::new();
        if zone == 3 {
            run_counter_add(state, &["passedZone3"], 1);
        }
        floor_pushes.extend(crate::rlv2::exploration::policy::rogue_2_difficulty::enter_floor(state, pkg, current, next_zone, now)?);
        state.save_part(crate::rlv2::common::RunSection::Module, &current["module"])?;
        state.save_part(crate::rlv2::common::RunSection::Inventory, &current["inventory"])?;
        let san = current
            .get("module")
            .and_then(|module| module.get("san"))
            .and_then(|san| san.get("sanity"))
            .and_then(Value::as_i64)
            .unwrap_or(100);
        let base = sancheck_group(pkg, theme, san)
            .unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
        let mode = current
            .get("game")
            .and_then(|game| game.get("mode"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let group = if mode == "CHALLENGE" {
            challenge_group(current, &base).unwrap_or(base)
        } else {
            base
        };
        let unlocked = crate::rlv2::exploration::policy::rogue_2_progress::run_development(state);
        let reroll_count = if free_reroll_available(pkg, unlocked.as_ref(), player) {
            1
        } else {
            0
        };
        let seq = next_event_index(state)?;
        events.push(json!({
            "index": format!("e_{seq}"),
            "type": "DICE",
            "content": dice_event_content(
                pkg,
                theme,
                crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Dice, &["zone", &group])?,
                current,
                detail,
                &group,
                true,
                reroll_count,
                Vec::new(),
                pool,
            ),
        }));
        set_event_seq(state, seq + 1)?;
        Ok(FloorContinuation { events, pushes: floor_pushes })
    }

    fn generate(f: &mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>> {
        if f.zone <= 1 {
            return Ok(None);
        }
        let current = f.state.get(&["rlv2", "current"]).or_internal("水月对局状态缺失")?;
        let detail = f.pkg.rogue_detail(f.theme).or_internal("水月主题配置缺失")?;
        let variations = rogue_2_combat::floor_variations(&detail, &current, f.zone, f.seed);
        let locked_kinds = if matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "EASY")) {
            let unlocked = rogue_2_progress::run_development(f.state);
            locked_map_kinds(f.pkg, &detail, unlocked.as_ref())
        } else {
            Vec::new()
        };
        let map = map::generate_rogue_2_run_zone(&crate::rlv2::catalog::loaded(f.pkg)?.columns, &detail, f.zone, f.seed, Some(f.config), variations, &locked_kinds);
        Ok(Some(GeneratedFloor { map, truth: None, fixed: false }))
    }

    fn locked_map_kinds(pkg: &Package, detail: &Record<'_>, unlocked: Option<&Value>) -> Vec<i64> {
        use crate::rlv2::exploration::policy::development::effects::{amount, Effect};
        detail.records("NodeTypeData").filter_map(|row| {
            let kind = row.i64("Key")?;
            let effect = match row.table("Value")?.str("Name")? {
                "风雨际会" => Effect::Sacrifice,
                "紧急运输" => Effect::Expedition,
                "误入奇境" => Effect::Portal,
                _ => return None,
            };
            (amount(pkg, rogue_2_progress::THEME, unlocked, effect, None) == 0).then_some(kind)
        }).collect()
    }

    fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
        rogue_2_story::take_scene(v.state, v.detail, v.current, &v.landing.zone_key, &v.landing.index)
    }
    fn before_queue(v: &mut NodeVisit<'_, '_, '_>, event: &Value) -> RuleResult {
        rogue_2_archive::node(v.state, v.landing.kind, &event["content"]["scene"])
    }
    fn after_queue(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
        rogue_2_commission::enter(&mut v.current["player"], v.landing.kind, v.key_edge);
        Ok(())
    }
    fn after_reveal(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
        let before = v.current["inventory"].clone();
        rogue_2_combat::enter_nonbattle(v.state, v.pkg, v.detail, v.current, v.landing.zone, v.landing.kind, v.now)?;
        if v.current["inventory"] != before {
            v.state.save_part(crate::rlv2::common::RunSection::Inventory, &v.current["inventory"])?;
        }
        Ok(())
    }
    fn before_save_player(v: &mut NodeVisit<'_, '_, '_>, player: &mut Value) -> RuleResult {
        if matches!(v.key_spend, Some(RouteKeySpend::Consumable)) {
            let cost = v.detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
            rogue_2_modes::progress(v.pkg, v.current, player, "ITEM_COST", "KEY_POINT", cost);
        }
        if let Some(name) = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind) {
            rogue_2_modes::progress(v.pkg, v.current, player, "NODE_ENTER", name, 1);
        }
        monthly::visit_water_node(v.state, v.pkg, &v.current["game"], v.landing.kind);
        collection::visit_node(v.state, v.pkg, v.now, v.landing.kind)
    }

    fn after_hidden(state: &mut PlayerState, _: &Package, _: &mut Value, _: &mut Value) -> RuleResult {
        run_counter_add(state, &["passedZones"], 1);
        Ok(())
    }
}

pub(in crate::rlv2) mod rogue_3 {
    use crate::rlv2::exploration::policy::*;

    pub(in crate::rlv2) const RULES: ExplorationRules = ExplorationRules {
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
        rogue_3_chaos::enter_zone(f.current, f.pkg, 1);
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
        rogue_3_chaos::enter_zone(f.current, f.pkg, zone);
        rogue_3_chaos::growth_reward(f.state, f.pkg, f.current, f.player, before);
        rogue_3_progress::enter_zone(f.state, f.pkg, f.current, zone);
        rogue_3_chaos::record_changes(f.state, f.pkg, f.current, f.now)?;
        rogue_3_story::prepare_expedition_return(f.state, f.pkg, f.current, zone)?;
        f.state.save_part(crate::rlv2::common::RunSection::Module, &f.current["module"])?;
        run_counter_add(f.state, &["passedZones"], 1);
        let seq = next_event_index(f.state)?;
        let event = predict_event(seq);
        set_event_seq(f.state, seq + 1)?;
        Ok(FloorContinuation { events: vec![event], pushes: Vec::new() })
    }

    pub(in crate::rlv2) fn rogue_3_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
        rogue_3_story::next_floor(current, zone)
    }
    fn generate(f: &mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>> {
        let current = f.state.get(&["rlv2", "current"]);
        let Some(id) = current.as_ref().and_then(rogue_3_modes::investigation) else { return Ok(None); };
        let detail = f.pkg.rogue_detail(f.theme).or_internal("萨米主题配置缺失")?;
        let (map, truth) = map::generate_investigation(crate::rlv2::catalog::loaded(f.pkg)?, &detail, id, f.zone, f.seed, Some(f.config), f.pool)?;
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
            let draw = v.reward_seed("rogue_3", "node")?;
            rogue_3_chaos::node_rewards(v.state, v.pkg, v.detail, v.current, v.landing.kind, v.landing.x, v.now, draw)?;
        }
        Ok(())
    }
    fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
        let draw=v.scene_seed("rogue_3","entry")?;
        Ok(rogue_3_story::scene(v.state, v.detail, v.current, &v.landing.zone_key, &v.landing.index,
            &v.landing.node, v.landing.kind, draw))
    }
    fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
        let draw=v.scene_seed("rogue_3","portal-options")?;
        rogue_3_story::filter_scene(v.state, v.current, scene, draw);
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
            v.state.save_present(v.current, &[crate::rlv2::common::RunSection::Inventory, crate::rlv2::common::RunSection::Buff])?;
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
}

pub(in crate::rlv2) mod rogue_4 {
    use crate::rlv2::exploration::policy::*;

    pub(in crate::rlv2) const RULES: ExplorationRules = ExplorationRules {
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
        cols: &crate::rlv2::map::ColumnMaps,
        state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, map: &mut Value, seed: u64,
    ) {
        rogue_4_story::configure_floor(state, pkg, current, zone, map);
        let map_zone = &mut map["zones"][zone.to_string()];
        rogue_4_challenge::configure_floor(cols, pkg, current, zone, map_zone, seed);
        rogue_4_refresh::project(state, pkg, current, map_zone);
    }
    fn prepare_first(f: &mut FirstFloor<'_, '_>) -> RuleResult {
        if !f.retained {
            configure_floor(&crate::rlv2::catalog::loaded(f.pkg)?.columns, f.state, f.pkg, f.current, 1, f.map, f.seed);
        }
        rogue_4_mechanics::on_floor(f.state, f.pkg, f.current, f.player, 1, f.now)?;
        *f.module = f.current["module"].take();
        f.state.save_part(crate::rlv2::common::RunSection::Inventory, f.current["inventory"].take())?;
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
        let pushes = rogue_4_era::on_node_leave(state, pkg, current, now, zone, index, true)?;
        Ok(BeforeZoneFlow { redirected: false, pushes })
    }
    fn prepare_columns(f: &mut NextFloor<'_, '_, '_>, generated: &mut Value, _: Option<&mut Value>) -> RuleResult {
        let zone = f.entry.next_zone;
        if !f.entry.retained {
            configure_floor(&crate::rlv2::catalog::loaded(f.pkg)?.columns, f.state, f.pkg, f.current, zone, generated, f.seed);
        }
        rogue_4_mechanics::on_floor(f.state, f.pkg, f.current, f.player, zone, f.now)?;
        expedition::prepare_deferred_return(f.state, f.pkg, f.current)?;
        f.state.save_part(crate::rlv2::common::RunSection::Inventory, &f.current["inventory"])?;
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

    pub(in crate::rlv2) fn rogue_4_next(current: &Value, zone: i64, _: bool) -> Option<i64> {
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
        rogue_4_mechanics::move_cost(current);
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

    fn reroll(state: &mut PlayerState, pkg: &Package, now: i64, index: &str, theme: &str) -> RuleResult<bool> {
        crate::rlv2::runtime::ActionContext::new(state, pkg, now).decide(|candidate, pkg, now| {
            reroll_candidate(candidate, pkg, now, index, theme).map(|changed| {
                if changed { Decision::Commit(true) } else { Decision::Unchanged(false) }
            })
        })
    }

    fn reroll_stage(cols: &crate::rlv2::map::ColumnMaps, detail: &Record<'_>, zone: i64, ty: i64, rng: &mut SeededRng) -> Option<String> {
        let prefix = match ty {
            EV_BATTLE_SHOP => return map::shop_stage(cols, detail, "rogue_4", zone),
            1 => format!("ro4_n_{zone}_"),
            2 => format!("ro4_e_{zone}_"),
            _ => return None,
        };
        let pool = map::stage_pool(detail, &prefix);
        if pool.is_empty() {
            None
        } else {
            Some(pool[rng_below(rng, pool.len())].clone())
        }
    }

    fn reroll_candidate(
        state: &mut PlayerState, pkg: &Package, _now: i64, node_index: &str, theme: &str,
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

        let seed = crate::rlv2::random::RunRandom::load(state)?.derive(
            crate::rlv2::random::RngDomain::MapContent,
            &[theme, "reroll-node", zone_key, zone_id, node_index, &used_count.to_string()],
        );
        let mut rng = SeededRng::new(seed);
        let Some(mut next_type) = shop.map(|_| EV_BATTLE_SHOP)
            .or_else(|| rogue_4_story::forced_reroll(&current, zone_id))
            .or_else(|| rogue_4_refresh::pick(state, pkg, &detail, &current, zone_id, current_type, &mut rng))
        else {
            return Ok(false);
        };
        let floor = rogue_4_story::stage_pool_floor(&current, zone);
        let mut next_stage = reroll_stage(&crate::rlv2::catalog::loaded(pkg)?.columns, &detail, floor, next_type, &mut rng);
        if matches!(next_type, 1 | 2) && next_stage.is_none() && current_type != 1 {
            next_type = 1;
            next_stage = reroll_stage(&crate::rlv2::catalog::loaded(pkg)?.columns, &detail, floor, next_type, &mut rng);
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
            state.save_part(crate::rlv2::common::RunSection::Map, current["map"].take())?;
        }
        state.set_i64(&["rlv2", "current", "module", "fragment", "totalWeight"], rogue_4_mechanics::total_weight(&current))?;
        Ok(true)
    }

    /// 战斗节点走 moveAndBattleStart，普通移动不能触发战斗。

    fn enter(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
        let draw = v.reward_seed("rogue_4", "node")?;
        rogue_4_mechanics::on_node(v.state, v.pkg, v.detail, v.current, v.landing.kind, v.now, draw)?;
        if v.first_visit() {
            let node = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind);
            crate::rlv2::exploration::development::grant_node_growth(v.state, v.pkg, v.detail, v.current, node, v.now)?;
        }
        Ok(())
    }
    fn custom_event(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<Value>> {
        if v.landing.kind != rogue_4_mechanics::EV_ALCHEMY {
            return Ok(None);
        }
        let mut event = rogue_4_mechanics::open_alchemy(v.current, v.index);
        event["content"]["alchemy"]["isEnd"] = json!(v.landing.node["zone_end"].as_bool().unwrap_or(false));
        if rogue_4_era::alchemy_blocked(v.current, v.now, v.index) {
            event["content"]["alchemy"]["canAlchemy"] = json!(false);
            crate::ext::ext_set(
                v.state, &["rlv2", "run", "sarkaz", "philosophyBlocked"], event["index"].clone(),
            )?;
        }
        Ok(Some(event))
    }
    fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
        let draw=v.scene_seed("rogue_4","route")?;
        Ok(rogue_4_story::scene(v.state, v.current, &v.landing.node, v.landing.zone, draw)
            .map(str::to_owned))
    }
    fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
        rogue_4_story::filter_options(v.state, v.current, scene);
        if v.landing.kind == EV_WISH {
            let draw=v.reward_seed("rogue_4","wish")?;
            rogue_4_wish::configure(v.pkg, v.detail, v.current, &v.current["player"], scene, draw)?;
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
}

pub(in crate::rlv2) mod rogue_5 {
    use crate::rlv2::exploration::policy::*;

    pub(in crate::rlv2) const RULES: ExplorationRules = ExplorationRules {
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
        f.state.save_part(crate::rlv2::common::RunSection::Player, current["player"].take())?;
        f.state.save_part(crate::rlv2::common::RunSection::Module, current["module"].take())?;
        recruit::reward_stashed_recruit_on_floor(f.state, f.pkg, &detail, &mut current, 1, f.now)?;
        f.state.save_part(crate::rlv2::common::RunSection::Inventory, current["inventory"].take())?;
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
        let wrath = v.reward_seed("rogue_5","node-wrath")?;
        crate::rlv2::rogue_5_combat::wrath_on_nonbattle_entry(v.pkg, v.current, wrath);
        rogue_5_mechanics::on_enter(v.state, v.pkg, v.current, v.landing.zone, v.landing.kind)?;
        if v.first_visit() {
            rogue_5_copper::grant_nonbattle_rewards(v.state, v.pkg, v.detail, v.current, v.now)?;
            let agent_rewards = v.reward_seed("rogue_5","agent-node-rewards")?;
            rogue_5_copper::agent::grant_node_rewards(
                v.state, v.pkg, v.detail, v.current, v.landing.zone, &v.landing.index, v.landing.kind, agent_rewards, v.now,
            )?;
            if !portal::is_sky_zone(v.current, v.landing.zone) {
                let node = v.pkg.enum_name("enum__Torappu_RoguelikeEventType", v.landing.kind);
                crate::rlv2::exploration::development::grant_node_growth(v.state, v.pkg, v.detail, v.current, node, v.now)?;
            }
        }
        Ok(())
    }
    fn shop_override(v: &mut NodeVisit<'_, '_, '_>, _: bool) -> RuleResult<Option<Value>> {
        let (zone, node) = (&v.landing.zone_key, &v.landing.index);
        if !rogue_5_mechanics::is_sky_shop(v.current, zone, node) {
            return Ok(None);
        }
        let shop = rogue_5_mechanics::sky_shop(v.state, v.pkg, v.current, v.detail, zone, node, v.now, v.index)?;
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
}
