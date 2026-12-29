use super::*;

use crate::development::effects::{self as native_growth, Effect as Growth};

pub(super) const RULES: ExplorationRules = ExplorationRules {
    later: NextFloorRules { enter_grid: Some(enter_grid), ..NextFloorRules::BASE },
    map: &map::WALKABLE,
    movement: MovementRules {
        resident_is_battle: true, hidden_duel_is_scene: true, ..MovementRules::BASE
    },
    exit: ExitRules {
        chase: rogue_6_mechanics::take_hunt_clear,
        recall: |state, current, zone| {
            if !(1000..1004).contains(&zone) { return Ok(false); }
            rogue_6_mechanics::take_recall(state, current)
        },
        ..ExitRules::BASE
    },
    node: NodeRules {
        extra_shop: |kind| matches!(kind, mercenary::NODE | shop::ROGUE_6_SCRAP_SHOP),
        shop: shop_override, scene: scene_id, filter_scene, before_queue, custom_event,
        rest_heal: true, ..NodeRules::BASE
    },
    portal: PortalRules { blocked_return: "请先完成黑潭当前节点", hunt: Some(HuntRules { waiting: rogue_6_mechanics::hunt_waiting, start: start_hunt }), ..PortalRules::BASE },
    ..ExplorationRules::BASE
};
fn enter_grid(f: &mut NextFloor<'_, '_, '_>) -> RuleResult<Vec<Value>> {
    let (state, pkg, current, player) = (&mut *f.state, f.pkg, &mut *f.current, &mut *f.player);
    let (zone, next_zone, now, theme, map_seed, quiet_room, node_type) =
        (f.source_zone, f.entry.next_zone, f.now, f.theme, f.seed, f.quiet_room, f.node_type);
    let (recalled, chased) = (f.entry.recalled, f.entry.chased);
    let remain = current["module"]["gridZone"]["stepRemain"].i64_or_zero().max(0);
    let unlocked = super::development::run_unlocked(state);
    if !chased && matches!(node_type, Some(8_388_608 | 16_777_216)) {
        let hp = native_growth::linked(pkg,theme,unlocked.as_ref(),&current["game"],Growth::PassageMaxHp,None);
        add_hp(player, "max", hp);
        add_hp(player, "current", hp);
    }
    let extra = if quiet_room {
        0
    } else if chased {
        -1
    } else if node_type == Some(16_777_216) {
        remain
    } else {
        let hope = player["property"]["population"]["max"].i64_or_zero();
        player["property"]["population"]["max"] = json!(hope.saturating_add(remain));
        run_counter_add(state, &["hopeGained"], remain);
        0
    };
    super::rogue_6_difficulty::apply_floor_toll(pkg, current, player);
    let mut pushes = scrap::on_new_floor(state, pkg, current, now)?;
    super::rogue_6_relics::triggers::finish_cache(state, pkg, current, player, now, &mut pushes)?;
    if !recalled {
        super::collection::record_zone3_roster(state, pkg, current, zone)?;
        pushes.extend(super::expedition::on_new_floor(state, pkg, current, player, now)?);
    }
    player["cursor"] = super::rogue_6_mechanics::enter_floor(state, pkg, current, next_zone, map_seed, extra, recalled, chased, &mut pushes)?;
    let entered = player["cursor"]["zone"].i64_or_zero();
    let id = current["map"]["zones"][entered.to_string()]["id"].str_or_empty();
    let id = if recalled && id == "zone_4" { "zone_4_1" } else { id }.to_owned();
    let same_region = recalled && id != "zone_4_1";
    pushes.extend(super::rogue_6_relics::triggers::enter_floor(
        state, pkg, current, player, &id, same_region, now,
    )?);
    state.save_part("inventory", &current["inventory"])?;
    if super::rogue_6_bands::on_enter_floor(state, pkg, current, player, entered, recalled)? {
        state.save_part("troop", &current["troop"])?;
    }
    if !recalled {
        super::monthly::record_completed_grid_zone(state, pkg, current, zone)?;
        super::training::pass_zone(state, current, zone)?;
        if zone > 0 {
            super::collection::pass_zone(state, pkg, current, zone, now)?;
        }
    }
    run_counter_add(state, &["passedZones"], 1);
    player["state"] = json!("WAIT_MOVE");
    Ok(pushes)
}


fn custom_event(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<Value>> {
    if v.landing.kind != event_kind::RESIDENT {
        return Ok(None);
    }
    let stage = v.landing.node.field_str("stage").or_internal("居民据点缺少关卡")?;
    v.detail.dict_record("Stages", stage).or_internal("居民据点关卡不在原包中")?;
    Ok(Some(crate::common::pending_event("BATTLE", v.index, json!({"battle":{"state":0}}))))
}

fn shop_override(v: &mut NodeVisit<'_, '_, '_>, closed: bool) -> RuleResult<Option<Value>> {
    let previous = if !closed {
        crate::ext::ext_get(v.state, &["rlv2","run","scrapShops",&v.landing.zone_key,&v.landing.index])
    } else { None };
    if v.landing.kind != mercenary::NODE {
        return Ok(previous);
    }
    shop::build_employ_shop(v.state, v.pkg, v.detail, v.current, v.landing.zone, v.index, previous).map(Some)
}
fn duel_scene(v: &NodeVisit<'_, '_, '_>) -> Option<&'static str> {
    if v.landing.kind != event_kind::DUEL {
        return None;
    }
    match v.landing.node["stage"].as_str() {
        Some("ro6_duel_1") => Some("scene_ro6_sala1_enter"),
        Some("ro6_duel_2") => Some("scene_ro6_sala2_enter"),
        _ => None,
    }
}
fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
    let scene = rogue_6_mechanics::fifth_floor_scene(v.state, v.landing.zone, &v.landing.index)?
        .map(str::to_owned)
        .or_else(|| rogue_6_story::stage_scene(v.state, v.pkg, v.detail, v.current, &v.landing.node, v.landing.kind));
    Ok(scene.or_else(|| duel_scene(v).map(str::to_owned)))
}
fn before_queue(v: &mut NodeVisit<'_, '_, '_>, event: &Value) -> RuleResult {
    if event["type"] == "SCENE" && duel_scene(v).is_some_and(|id| event["content"]["scene"]["id"] == id) {
        // 同一坐标若随后打赢，原战斗收据会由 training::node 去重。
        super::super::training::node(v.state, v.current, v.landing.zone, &v.landing.index, "DUEL")?;
    }
    Ok(())
}
fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
    rogue_6_difficulty::project_exit_choices(v.pkg, v.current, scene);
    v.project_scene_cursor();
    rogue_6_story::filter_options(v.state, v.pkg, v.detail, v.current, scene, v.now);
    if let Some(choices) = scene["choices"].as_object_mut() {
        for (id, enabled) in choices {
            if let Some(allowed) = super::portal::grid_quest_choice_available(
                v.pkg, v.current, &v.current["player"], id,
            ) {
                *enabled = json!(i64::from(allowed));
            }
        }
    }
    Ok(())
}

fn start_hunt(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, stage_id: &str, squad: &Value, battle_id: &str,
) -> RuleResult {
    rogue_6_mechanics::start_hunt(state, now, stage_id, Some(battle_id))?;
    mercenary::record_squad(state, squad)?;
    rogue_6_battle::prepare(state, pkg, squad)
}
