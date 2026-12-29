use super::*;

pub(crate) fn dice_event_content(
    pkg: &Package,
    theme: &str,
    state: &mut PlayerState,
    event_seq: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    is_sancheck: bool,
    reroll_count: i64,
    reward: Vec<Value>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        state,
        current,
        detail,
        group,
        &format!("dice|{event_seq}"),
        pool_config,
    )?;
    if !reward.is_empty() {
        result.insert("reward".into(), Value::Array(reward));
    }
    let result = Value::Object(result);
    let reroll_count = crate::dice::projected_reroll_count(pkg, theme, &result, reroll_count)?;
    Ok(json!({
        "dice": {
            "result": result,
            "rerollCount": reroll_count,
            "_isSancheck": is_sancheck,
            "_done": false,
            "_history": [],
        }
    }))
}

pub(crate) fn pinned_scene_content(
    menus: crate::catalog::SceneMenus<'_>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene_id: &str,
) -> RuleResult<Value> {
    pinned_scene_content_inner(menus, None, detail, current, player, scene_id)
}

pub(crate) fn pinned_scene_content_native(
    pkg: &Package, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str,
) -> RuleResult<Value> {
    pinned_scene_content_inner(crate::catalog::loaded(pkg)?.menus(), Some(pkg), detail, current, player, scene_id)
}

fn pinned_scene_content_inner(
    menus: crate::catalog::SceneMenus<'_>,
    pkg: Option<&Package>, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str,
) -> RuleResult<Value> {
    let mut menu = encounter::SceneMenu::default();
    let rows = detail_choices(detail)?;
    let ids=encounter::scene_choices(menus, detail,scene_id,&rows)?
        .ok_or_else(||RuleError::bad_request(format!("没有为当前场景定义可用菜单：{scene_id}")))?;
    for id in ids {
        let choice = some_or!(rows.iter().find(|choice| choice.id == id), continue);
        let theme = current["game"]["theme"].as_str().unwrap_or_default();
        let enabled = scene::scene_choice_available_with_pkg(pkg, current, player, detail, choice)
            && !rewards::dual_recruit_choice(theme, choice);
        menu.insert(id, enabled, Vec::new());
    }
    let mut scene = menu.finish(scene_id);
    if current["game"]["theme"] == Topic::Rogue2.id() {
        crate::rogue_2_events::safe_house_followup(detail, current, &mut scene);
    }
    crate::scene::ensure_exit(&mut scene);
    Ok(scene)
}

pub fn repair_empty_stashed_ticket_choices(pkg: &Package, current: &mut Value) {
    // This existing load-time hook also refreshes the one old native light
    // threshold that could leave a legitimate open menu disabled on reconnect.
    if current["game"]["theme"] == "rogue_2" {
        let id = "choice_ro2_san1_2";
        if let Some(detail) = pkg.rogue_detail("rogue_2") {
            crate::rogue_2_events::repair_safe_house_pending(&detail, current);
            let allowed = scene::find_choice(&detail, id)
                .and_then(|row| scene::authored_choice_condition(current, &detail, &row));
            if let Some(allowed) = allowed {
                if let Some(pending) = current.pointer_mut("/player/pending").and_then(Value::as_array_mut) {
                    for event in pending.iter_mut().filter(|event| event["type"] == "SCENE") {
                        if event["content"]["scene"]["id"] == "scene_ro2_san1_enter" {
                            if let Some(flag) = event.pointer_mut("/content/scene/choices")
                                .and_then(|choices| choices.get_mut(id)).filter(|flag| flag.is_i64())
                            {
                                *flag = json!(i64::from(allowed));
                            }
                        }
                    }
                }
            }
        }
        return;
    }
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let detail = some_or!(pkg.rogue_detail("rogue_6"), return);
    crate::rogue_6_story::repair_wish_pending(&detail, current);
    if recruit::stashed_ticket_count(current) != 0 { return; }
    let pending = some_or!(current.pointer_mut("/player/pending").and_then(Value::as_array_mut), return);
    for choices in pending.iter_mut().filter_map(|event| {
        event.pointer_mut("/content/scene/choices").and_then(Value::as_object_mut)
    }) {
        for (id, enabled) in choices.iter_mut() {
            if *enabled != 0
                && scene::find_choice(&detail, id).is_some_and(|choice| choice.ty == CHOICE_USE_STASHED_TICKET)
            {
                *enabled = json!(0);
            }
        }
    }
}

pub(crate) fn chain_scene_event(
    menus: crate::catalog::SceneMenus<'_>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene_id: &str,
    event_seq: i64,
) -> RuleResult<Value> {
    let scene = pinned_scene_content(menus, detail, current, player, scene_id)?;
    Ok(pending_event("SCENE", event_seq, json!({"scene": scene})))
}

pub(super) fn chain_scene_event_native(
    pkg: &Package, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str, event_seq: i64,
) -> RuleResult<Value> {
    let scene = pinned_scene_content_native(pkg, detail, current, player, scene_id)?;
    Ok(pending_event("SCENE", event_seq, json!({"scene": scene})))
}

pub(super) fn portal_scene_destination(
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<(String, i64)> {
    let node = cursor_node(current)?.node;
    if node.field_i64("type") != Some(EV_PORTAL) {
        return None;
    }
    routes::omen_portal(detail, choice)
}

pub(crate) fn stage_exists(detail: &Record<'_>, stage_id: &str) -> bool {
    detail.records("Stages").any(|entry| entry.str("Key") == Some(stage_id))
}

pub(super) fn incident_battle_stage(
    detail: &Record<'_>,
    theme: &str,
    choice_id: &str,
    description: &str,
) -> Option<String> {
    let theme_number = theme.strip_prefix("rogue_")?;
    let prefix = format!("choice_ro{theme_number}_");
    let family = choice_id
        .strip_prefix(&prefix)
        .or_else(|| choice_id.strip_prefix("choice_"))?;
    let family = if theme == "rogue_2" {
        family.strip_prefix('t')?
    } else {
        family.strip_prefix("bat")?
    };
    let node_number = family.split('_').next()?.parse::<usize>().ok()?;
    if theme == "rogue_6" && !(1..=5).contains(&node_number) {
        return None;
    }
    let normal = format!("ro{theme_number}_t_{node_number}");
    let elite = format!("ro{theme_number}_e_t_{node_number}");
    let difficult = description.contains("艰难") || description.contains("极其");
    if difficult && stage_exists(detail, &elite) {
        Some(elite)
    } else if stage_exists(detail, &normal) {
        Some(normal)
    } else if stage_exists(detail, &elite) {
        Some(elite)
    } else {
        None
    }
}
