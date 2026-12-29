use super::*;

pub(crate) fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let style = selection::for_theme(theme).scene;
    let prefix = format!("{theme}_");
    for (key, value) in dtnext_data::record::key_values(detail.list("Items")) {
        if !key.starts_with(&prefix) {
            continue;
        }
        let Some(ty) = crate::content::item_type_name(&value) else { continue; };
        let matched = match kind {
            "relic" => {
                ty == "RELIC"
                    && matches!(value.enum_value("Rarity"), Some(2..=4))
                    && !key.contains("_boss_")
                    && !style.excludes_relic(detail, key)
                    && !(matches!(theme, "rogue_5" | "rogue_6")
                        && key
                            .strip_prefix(&prefix)
                            .is_some_and(|id| id.starts_with("relic_final_")))
            }
            "totem" => {
                ty == "TOTEM"
                    && !(theme == "rogue_3" && key.contains("_boss"))
            }
            "ticket" => ty == "RECRUIT_TICKET",
            "tool" => ty == "ACTIVE_TOOL",
            "vision" => ty == "VISION" && (theme != "rogue_3" || key == "rogue_3_vision_item"),
            "fragment" => ty == "FRAGMENT",
            _ => false,
        };
        if matched {
            out.push(key.to_string());
        }
    }
    out
}

pub(crate) fn item_pool_kind(kind: &str) -> PoolKind {
    match kind {
        "relic" => PoolKind::ItemRelic,
        "totem" => PoolKind::ItemTotem,
        "ticket" => PoolKind::ItemTicket,
        "tool" => PoolKind::ItemTool,
        "vision" => PoolKind::ItemVision,
        "fragment" => PoolKind::ItemFragment,
        _ => PoolKind::ItemRelic,
    }
}

fn scene_pool(detail: &Record<'_>, theme: &str, node_type: i64) -> Vec<String> {
    let style = selection::for_theme(theme).scene;
    if style == SceneStyle::Commission && node_type == EV_PORTAL {
        return vec!["scene_ro2_teleport_enter".into()];
    }
    let mut all = Vec::new();
    let mut themed = Vec::new();
    let short = format!("scene_ro{}_", theme_number(theme));
    let list = some_or!(detail.list("ChoiceScenes"), return all);
    for entry in list.records() {
        let key = some_or!(entry.str("Key"), continue);
        if !key.ends_with("_enter") {
            continue;
        }
        if theme == "rogue_6"
            && node_type != EV_EVACUATE
            && key.starts_with("scene_ro6_evacuate")
        {
            continue;
        }
        if style.reserved(key) {
            continue;
        }
        if theme == "rogue_1" {
            let matches_node = match node_type {
                EV_REST => key == "scene_rest_enter",
                64 => key.starts_with("scene_treasure"),
                128 => key.starts_with("scene_ent"),
                _ => !key.starts_with("scene_treasure") && !key.starts_with("scene_ent")
                    && key != "scene_rest_enter" && key != "scene_startbuff_enter"
                    && !menu::is_route_scene(key),
            };
            if matches_node {
                all.push(key.to_owned());
            }
            continue;
        }
        if matches!(theme, "rogue_3" | "rogue_4")
            && (node_type == crate::event_kind::ENTERTAINMENT)
                != key.strip_prefix(&short).is_some_and(|family| family.starts_with("ent"))
        {
            continue;
        }
        // 岁兽残识的专属节点由 portal::sky 按类型指定，普通不期而遇没有对应的烛火状态。
        if theme == "rogue_5"
            && node_type == 32
            && ["scene_ro5_lokk", "scene_ro5_heaven", "scene_ro5_market", "scene_ro5_trash", "scene_ro5_swpp"]
                .iter()
                .any(|family| key.starts_with(family))
        {
            continue;
        }
        all.push(key.to_string());
        if key.starts_with(&short) {
            themed.push(key.to_string());
        }
    }
    if theme == "rogue_1" {
        return all;
    }
    let base = if themed.is_empty() { all } else { themed };
    // 部分主题的 wish 对应 chest，expedition 对应 scout。原名优先。
    let families: &[&str] = match node_type {
        EV_REST => &["_rest"],
        EV_WISH => &["_wish", "_chest"],
        EV_SACRIFICE => &["_sacrifice"],
        EV_PORTAL => &["_portal"],
        262_144 if theme == "rogue_6" => &["_sala"],
        8_388_608 if theme == "rogue_6" => &["_final"],
        EV_EVACUATE if theme == "rogue_6" => &["_evacuate"],
        EV_EXPEDITION => &["_expedition", "_scout"],
        EV_STORY | EV_STORY_HIDDEN => &["_story"],
        _ => &[],
    };
    for &needle in families {
        let hit: Vec<_> = base.iter().filter(|scene| scene.contains(needle)).cloned().collect();
        if !hit.is_empty() {
            return hit;
        }
    }
    let special = [
        "_story",
        "_portal",
        "_sacrifice",
        "_sala",
        "_rest",
        "_chest",
        "_wish",
        "_task",
        "_scout",
        "_expedition",
        "_month",
        "_startbuff",
        "_fin",
    ];
    let generic: Vec<String> = base
        .iter()
        .filter(|scene| {
            (!special.iter().any(|needle| scene.contains(needle))
                || (theme == "rogue_6"
                    && node_type == 32
                    && matches!(
                        scene.as_str(),
                        "scene_ro6_task1_enter" | "scene_ro6_task2_enter"
                    )))
                && !(theme == "rogue_6"
                    && [
                        "_bomb1_",
                        "_chimera2_",
                        "_revive_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                        "_end4_",
                        "_end5_",
                        "_surprise_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
                && !(theme == "rogue_5"
                    && [
                        "_heaven3_",
                        "_bosslokk_",
                        "_camp1_",
                        "_camp2_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                        "_end4_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
        })
        .cloned()
        .collect();
    if generic.is_empty() { base } else { generic }
}

pub(crate) fn build_scene_content(
    pkg: &Package,
    state: &mut PlayerState,
    detail: &Record<'_>,
    theme: &str,
    node_type: i64,
    current: &Value,
    player: &Value,
    now: i64,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let rules = selection::for_theme(theme);
    if let Some(offer) = rules.scene.commissioned(state, current, node_type, detail, player, event_index) {
        return Ok(offer);
    }
    let mut scenes = scene_pool(detail, theme, node_type);
    let rest = rules.scene.rest_menu(node_type, current, &mut scenes);

    if theme == "rogue_3" {
        scenes.retain(|id| match id.as_str() {
            "scene_ro3_normal3_enter" => node_type == crate::event_kind::INCIDENT,
            "scene_ro3_pick1_enter" => {
                let zone = player["cursor"]["zone"].i64_or_zero().to_string();
                node_type == crate::event_kind::INCIDENT && current["map"]["zones"][&zone]["id"].as_str()
                    .is_some_and(|id| crate::map::registered_portal(detail, id))
            }
            _ => true,
        });
    }
    if theme == "rogue_6" && node_type == 32 {
        let zone = player["cursor"]["zone"].i64_or_zero();
        scenes.retain(|id| match id.as_str() {
            "scene_ro6_normal2_enter" => (1002..=1004).contains(&zone),
            "scene_ro6_normal5_enter" => zone == 1003,
            "scene_ro6_task1_enter" => (1003..=1004).contains(&zone),
            "scene_ro6_task2_enter" => (1001..=1003).contains(&zone),
            _ => true,
        });
    }
    if theme == "rogue_6" && node_type == EV_PORTAL {
        let zone = player["cursor"]["zone"].i64_or_zero();
        scenes.retain(|id| {
            id.strip_prefix("scene_ro6_portal")
                .and_then(|tail| tail.as_bytes().first().copied())
                .filter(u8::is_ascii_digit)
                .is_some_and(|n| portal::portal_family_available(usize::from(n - b'0'), zone))
        });
    }
    RuleError::reject_if(scenes.is_empty(), "该主题没有可用的场景事件")?;
    let mut rng = SeededRng::new(crate::random::keyed(
        state, current, "scene", &format!("{node_type}|{event_index}"),
    ));
    let all_choices = detail_choices(detail)?;
    let menus = crate::catalog::loaded(pkg)?.menus();
    // 保留种子已经抽中的可用事件。缺少入口菜单时仅在同类候选中无放回重抽。
    let (scene_id, exact) = loop {
        let index = pool_index(&mut rng, &scenes, pool_config, PoolKind::Scene)
            .or_bad_request("场景池没有已启用且有菜单的候选")?;
        let id = scenes.remove(index);
        let choices = encounter::scene_choices(menus, detail, &id, &all_choices)?;
        if choices.is_some() || rest.is_some() || pkg.allows_custom_rlv2_rules()
            || (theme == "rogue_5" && node_type == EV_REST && id.starts_with("scene_ro5_rest"))
        {
            break (id, choices);
        }
    };
    let stem = scene_id
        .strip_prefix("scene_")
        .unwrap_or(&scene_id)
        .strip_suffix("_enter")
        .unwrap_or("")
        .to_string();
    let family_prefix = format!("choice_{stem}_");
    let selected: Vec<&ChoiceRow> = if let Some(menu) = rest {
        let ids: Vec<_> = menu.pool.iter().map(|suffix| format!("{family_prefix}{suffix}")).collect();
        let mut selected: Vec<_> = pool_pick_indices(
            &mut rng, &ids, menu.count, pool_config, PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i]))
        .collect();
        for suffix in menu.fixed {
            let id = format!("{family_prefix}{suffix}");
            if pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &id)) != Some(0) {
                selected.extend(all_choices.iter().find(|choice| choice.id == id));
            }
        }
        selected
    } else if theme == "rogue_5" && node_type == EV_REST && stem.starts_with("ro5_rest") {
        let ids: Vec<_> = [1, 3, 4, 5, 6, 7, 8, 9, 11].into_iter()
            .filter(|n| !matches!(n, 4 | 8) || recruit::stashed_ticket_count(current) > 0)
            .map(|suffix| format!("{family_prefix}{suffix}"))
            .filter(|id| all_choices.iter().any(|choice| choice.id == *id
                    && scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice)))
            .collect();
        let mut selected: Vec<_> = pool_pick_indices(&mut rng, &ids, 3, pool_config, PoolKind::SceneChoice)
            .into_iter().filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i])).collect();
        let harvest = format!("{family_prefix}2");
        if pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &harvest)) != Some(0)
            && menu::rest_harvest_unlocked(pkg, current)
        {
            selected.extend(all_choices.iter().find(|choice| choice.id == harvest));
        }
        selected
    } else if let Some(mut ids) = exact {
        if scene_id == "scene_exchange_enter" {
            ids.retain(|id| id != "choice_exchange_6");
            let picks = pool_pick_indices(&mut rng, &ids, 3, pool_config, PoolKind::SceneChoice);
            ids = picks.into_iter().map(|i| ids[i].clone()).collect();
            ids.push("choice_exchange_6".into());
        }
        ids.iter()
            .filter_map(|id| all_choices.iter().find(|choice| choice.id == *id))
            .collect()
    } else {
        let cap=crate::catalog::loaded(pkg)?.table("sceneSelection")["customFamilyChoiceCap"].as_u64()
            .and_then(|n|usize::try_from(n).ok()).filter(|n|*n>0).or_internal("缺少有效的自定义场景选项上限")?;
        let family: Vec<_> = all_choices
            .iter()
            .filter(|choice| choice.id.starts_with(&family_prefix) && choice.ty != 1)
            // 梦中之会的 11–20 是第二轮交换，均通往醒来场景。
            .filter(|choice| scene_id != "scene_ro2_exchange_enter"
                || choice.next_scene != "scene_ro2_exchange_10")
            .filter(|choice| {
                pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &choice.id))
                    != Some(0)
            })
            .filter(|choice| scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice))
            .collect();
        let count = if family.is_empty() {
            0
        } else {
            1 + rng_below(&mut rng, family.len().min(cap))
        };
        let choice_ids: Vec<String> = family.iter().map(|choice| choice.id.clone()).collect();
        let mut selected: Vec<_> = pool_pick_indices(
            &mut rng,
            &choice_ids,
            count,
            pool_config,
            PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|index| family.get(index).copied())
        .collect();
        if scene_id == "scene_ro2_exchange_enter" {
            selected.extend(all_choices.iter().find(|choice| choice.id == "choice_ro2_exchange_10"));
        }
        selected
    };
    let mut menu = encounter::SceneMenu::default();
    let unlocked = (theme == "rogue_6")
        .then(|| development::run_unlocked(state))
        .flatten();
    for choice in selected {
        if !rules.show_choice(state, pkg, detail, current, &choice.id, now, false) {
            continue;
        }
        if choice.id == "choice_ro6_rest_7"
            && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) == 0
        {
            continue;
        }
        let enabled = scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice)
            && !rewards::dual_recruit_choice(theme, choice);
        let rewards = if enabled {
            roll_choice_rewards(
                state,
                detail,
                theme,
                current,
                &stem,
                choice,
                event_index,
                pool_config,
            )
        } else {
            Vec::new()
        };
        let enabled = enabled && (choice.id != "choice_bottle3_2" || rewards.len() == 1);
        menu.insert(choice.id.clone(), enabled, rewards);
    }
    if theme == "rogue_6"
        && node_type == EV_REST
        && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) > 0
    {
        let has_ticket = recruit::stashed_ticket_count(current) > 0;
        menu.insert("choice_ro6_rest_7", has_ticket, Vec::new());
    }
    Ok(menu.finish(&scene_id))
}
