use super::planning::{has_pending, prepare_route};
use super::*;

fn finish_grid_route(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    plan: &MovePlan,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let current = state
        .get(&["rlv2", "current"])
        .or_bad_request("当前对局状态缺失")?;
    let map = current.get("map").cloned().or_bad_request("当前地图缺失")?;
    let zone = plan.zone;
    let ordinary_zone = (1000..=1005).contains(&zone);
    let weather = crate::rogue_6_mechanics::active_weather(&current, zone);
    let last = plan.destination_id();
    let landing = plan.tunnel_exit.as_deref().unwrap_or(last);
    let radius = dynamics::view_radius(state, pkg, &current, true)?;
    let route = GridRoute {
        pkg,
        plan,
        now,
        last,
        landing,
        ordinary_zone,
        weather,
    };
    let mut draft = RouteDraft {
        state,
        current,
        map,
        changed: BTreeSet::from([last.to_string()]),
    };
    route.record_visits(&mut draft)?;
    route.clear_passed(&mut draft)?;
    route.traverse(&mut draft, radius);
    let reveals = route.refresh_zone(&mut draft)?;
    route.arrive(draft, reveals)
}

// 黑潭不是常规区域切换，进出时都保留不可携带至下一区域的加工品。
pub(crate) fn leave_if_exhausted(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    if current["module"]["gridZone"]["stepRemain"].as_i64()
        == Some(0)
        && !has_pending(player)
    {
        return leave(state, current, player, zone);
    }
    Ok(false)
}

enum Terminal<'a> {
    Move,
    Quest,
    Battle {
        stage_id: &'a str,
        battle_id: &'a str,
        squad: &'a Value,
    },
}

impl Terminal<'_> {
    fn validate(&self, plan: &MovePlan) -> RuleResult {
        let is_battle = is_battle(plan.kind) && plan.kind != DUEL;
        match self {
            Self::Quest if !matches!(plan.kind, RESIDENT | EMERGENCY_AID) => {
                Err(RuleError::bad_request("剧情目的地已改变"))
            }
            Self::Move if is_battle => Err(RuleError::bad_request("战斗节点必须使用网格战斗入口")),
            Self::Battle { .. } if !is_battle => {
                Err(RuleError::bad_request("目标节点不是战斗节点"))
            }
            Self::Battle { stage_id, .. }
                if stage_id.is_empty() || plan.stage.as_deref() != Some(*stage_id) =>
            {
                Err(RuleError::bad_request("请求关卡与网格战斗节点不匹配"))
            }
            _ => Ok(()),
        }
    }
}

fn execute_route(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
    terminal: Terminal<'_>,
) -> RuleResult<Vec<Value>> {
    let current = state.get(&["rlv2", "current"]).or_bad_request("当前对局状态缺失")?;
    let plan = prepare_route(state, pkg, &current, route, matches!(terminal, Terminal::Quest))?;
    terminal.validate(&plan)?;

    if matches!(terminal, Terminal::Move) {
        use crate::rogue_6_relics::surprise;
        if let Some(vehicle) = plan.vehicle.as_ref().filter(|vehicle| {
            current["module"]["scrap"]["inventory"][&vehicle.inst_id]["id"].as_str()
                == Some("rogue_6_scrap_M_07")
                && surprise::roll(state, pkg, &current, plan.zone, &plan.origin, &vehicle.inst_id)
        }) {
            let pushes = surprise::enter(state, pkg, current, &vehicle.inst_id, now)?;
            return Ok(pushes);
        }
    }
    let cost = current["module"]["gridZone"]["stepRemain"].i64_or_zero() - plan.remaining_ap;
    crate::training::spent(state, &current, "moveAp", cost)?;
    if plan.wandering_resident {
        crate::training::spent(state, &current, "bandits", 1)?;
    } else if plan.opens_event() && plan.kind != RESIDENT {
        crate::training::nonbattle_node(
            state, &current, plan.zone, plan.destination_id(), plan.kind,
        )?;
    }
    state.set_i64(
        &["rlv2", "current", "module", "gridZone", "stepRemain"],
        plan.remaining_ap,
    )?;
    if plan.opens_event() {
        let destination = GridLanding { plan: &plan };
        match terminal {
            Terminal::Move | Terminal::Quest => {
                crate::exploration::open_grid_landing(state, pkg, now, destination)?;
            }
            Terminal::Battle { battle_id, squad, .. } => {
                use crate::exploration::{plan_grid_landing, LandingIntent};
                let landing_current = crate::common::require_current(state)?;
                let landing = plan_grid_landing(state, &landing_current, destination, LandingIntent::Battle)?;
                crate::battle::start_battle_at_grid_landing(state, pkg, now, landing)?;
                let mut battle = crate::ext::ext_get(state, &["rlv2", "battle"])
                    .or_internal("网格战斗启动后缺少战斗状态")?;
                battle["battleId"] = json!(battle_id);
                crate::ext::ext_set(state, &["rlv2", "battle"], battle)?;
                crate::mercenary::record_squad(state, squad)?;
            }
        }
    } else {
        state.set_value(
            &["rlv2", "current", "player", "cursor", "position"],
            &plan.destination,
        )?;
    }
    let pushes = finish_grid_route(state, pkg, &plan, now)?;
    if let Terminal::Battle { squad, .. } = terminal {
        crate::rogue_6_battle::prepare(state, pkg, squad)?;
        crate::battle::record_battle_squad(state, squad)?;
    }
    Ok(pushes)
}

pub(super) fn quest_move(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, destination: &str,
) -> RuleResult<Vec<Value>> {
    execute_route(state, pkg, now, &json!([destination]), Terminal::Quest)
}

pub fn move_to(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
) -> RuleResult<Vec<Value>> {
    if let Some(pushes) = reopen_current_merchant(state, pkg, now, route)? {
        return Ok(pushes);
    }
    execute_route(state, pkg, now, route, Terminal::Move)
}

fn reopen_current_merchant(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
) -> RuleResult<Option<Vec<Value>>> {
    use crate::{rogue_6_relics::triggers, monthly, shop, training};

    let Some([target]) = route.as_array().map(Vec::as_slice) else {
        return Ok(None);
    };
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(None));
    let mut player = current["player"].clone();
    if current["game"]["theme"] != "rogue_6"
        || player["state"] != "WAIT_MOVE"
        || has_pending(&player)
    {
        return Ok(None);
    }
    let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(&current) else {
        return Ok(None);
    };
    let kind = some_or!(map_node["type"].as_i64().filter(|&kind| shop::is_rogue_6_merchant(kind)), return Ok(None));
    if target.as_str() != Some(&node) || dynamics::bandits(state, &zone).contains_key(&node) {
        return Ok(None);
    }
    if crate::exploration::shop_closed(&crate::catalog::loaded(pkg)?.columns, state, "rogue_6", kind) {
        return Ok(None);
    }
    let Some(mut shelf) = crate::ext::ext_get(state, &["rlv2", "run", "scrapShops", &zone, &node])
    else {
        return Ok(None);
    };
    RuleError::reject_if(scrap::overloaded(&current), "零件箱超载，无法移动")?;
    let remaining = current["module"]["gridZone"]["stepRemain"]
        .as_i64().filter(|&remain| remain > 0).or_bad_request("网格行动力不足")?;
    let detail = pkg.rogue_detail("rogue_6").or_internal("黑流树海主题缺失")?;

    let event = crate::next_event_index(state)?;
    training::spent(state, &current, "moveAp", 1)?;
    monthly::visit_node(state, pkg, kind);
    current["module"]["gridZone"]["stepRemain"] = json!(remaining - 1);
    // 原地进店需消耗行动力，并触发到店效果。零距离不计移动或载具使用。
    let mut pushes = scrap::movement_effects(
        state, pkg, &mut current, &mut player, now, kind, 0, 0, None,
    )?;
    pushes.extend(triggers::shop_visit(
        state, pkg, &mut current, &mut player, &zone, &node, kind, now,
    )?);
    triggers::dynamic_layers(state, pkg, &mut current);
    shop::sync_rogue_6_merchant_shelf(pkg, &detail, &current, &mut shelf);
    shop::sync_rogue_6_scrap_recycle(pkg, &mut shelf, &current, &detail);
    shop::project_rogue_6_shelf(&mut current, &zone, &node, &shelf);
    let mut pending = crate::runtime::pending::PendingQueue::from_player(&player);
    pending.extend([json!({
        "index": format!("e_{event}"),
        "type": "BATTLE_SHOP",
        "content": {"battleShop": shelf},
    })]);
    pending.install(&mut player);
    player["state"] = json!("PENDING");
    state.save_part("module", current["module"].take())?;
    state.save_part("player", player)?;
    if let Some(inventory) = current.get_mut("inventory") {
        state.save_part("inventory", inventory.take())?;
    }
    pushes.push(push::node_arrive(kind));
    Ok(Some(pushes))
}

pub(crate) fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<Vec<Value>> {
    execute_route(
        state,
        pkg,
        now,
        route,
        Terminal::Battle {
            stage_id,
            battle_id,
            squad,
        },
    )
}

pub fn empty_step(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Vec<Value>> {
    let mut current = common::require_current(state)?;
    let mut player = current.get("player").cloned().or_bad_request("当前玩家状态缺失")?;
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_6"), "网格区域仅适用于 rogue_6")?;
    RuleError::reject_if(player.field_str("state") != Some("WAIT_MOVE") || has_pending(&player), "当前不能消耗网格空步")?;
    RuleError::reject_if(scrap::overloaded(&current), "零件箱超载，无法消耗网格空步")?;
    let remain = current["module"]["gridZone"]["stepRemain"].i64_or_zero();
    RuleError::reject_if(remain <= 0, "网格行动力不足")?;
    current["module"]["gridZone"]["stepRemain"] = json!(remain - 1);
    crate::run_counter_add(state, &["emptySteps"], 1);
    crate::training::spent(state, &current, "moveAp", 1)?;
    let mut pushes = Vec::new();
    if crate::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?
    {
        state.save_part("map", current["map"].take())?;
        state.save_part("player", player)?;
    }
    state.save_part("module", current["module"].take())?;
    Ok(pushes)
}

pub fn read_step_zero(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Vec<Value>> {
    let mut current = common::require_current(state)?;
    let player = current.get("player").cloned().or_bad_request("当前玩家状态缺失")?;
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_6"), "网格区域仅适用于 rogue_6")?;
    if current["module"]["gridZone"]["needConfirmStepZero"].as_bool()
        != Some(true)
    {
        return Ok(Vec::new());
    }
    let mut player = player;
    current["module"]["gridZone"]["needConfirmStepZero"] = json!(false);
    player["state"] = json!(if has_pending(&player) {
        "PENDING"
    } else {
        "WAIT_MOVE"
    });
    let mut pushes = Vec::new();
    if crate::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?
    {
        state.save_part("map", current["map"].take())?;
    }
    state.save_part("module", current["module"].take())?;
    state.save_part("player", player)?;
    Ok(pushes)
}
