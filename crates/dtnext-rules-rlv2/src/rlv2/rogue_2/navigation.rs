use super::*;
use crate::rlv2::{choice::dice_event_content, dice::{challenge_group, free_reroll_available, sancheck_group}};

pub(super) const RULES: ExplorationRules = ExplorationRules {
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
    floor_pushes.extend(super::rogue_2_difficulty::enter_floor(state, pkg, current, next_zone, now)?);
    state.save_part("module", &current["module"])?;
    state.save_part("inventory", &current["inventory"])?;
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
    let unlocked = super::rogue_2_progress::run_development(state);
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
            now,
            seq,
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
    let map = map::generate_rogue_2_run_zone(&detail, f.zone, f.seed, Some(f.config), variations, &locked_kinds);
    Ok(Some(GeneratedFloor { map, truth: None, fixed: false }))
}

fn locked_map_kinds(pkg: &Package, detail: &Record<'_>, unlocked: Option<&Value>) -> Vec<i64> {
    use super::development::effects::{amount, Effect};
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
        v.state.save_part("inventory", &v.current["inventory"])?;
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
