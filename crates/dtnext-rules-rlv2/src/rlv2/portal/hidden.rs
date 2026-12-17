use super::super::*;
pub(in crate::rlv2) fn destination(theme: &str, choice: &str) -> Option<String> {
    if theme != "rogue_4" {
        return None;
    }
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

fn hidden_relic_candidates<'a>(pkg: &Package, detail: &Record<'a>) -> Result<Vec<&'a str>, RuleError> {
    let items = detail.list("Items")
        .ok_or_else(|| RuleError::internal("missing Sarkaz item table"))?;
    // Preserve authored Items order so a held-relic filter cannot reorder the
    // seeded selection. SECRET relics in this pool are valid exchange items.
    let candidates = (0..items.len()).filter_map(|i| {
        let entry = items.table(i)?;
        let item = entry.table("Value")?;
        if pkg.enum_name("enum__Torappu_RoguelikeGameItemType", item.i64("Type")?) != Some("RELIC")
            || pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType", item.i64("SubType")?) != Some("SECRET")
            || item.bool("CanSacrifice") != Some(true)
        {
            return None;
        }
        entry.str("Key").filter(|id| !id.is_empty())
    }).collect::<Vec<_>>();
    if candidates.is_empty() {
        return Err(RuleError::internal("missing Sarkaz secret relic pool"));
    }
    Ok(candidates)
}

pub(in crate::rlv2) fn enter_hidden(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    target: &str,
    choice: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let relics = hidden_relic_candidates(pkg, detail)?;
    let zone_data = scrap::row(detail, "Zones", target)
        .ok_or_else(|| RuleError::bad_request("隐藏区域不在内容包中"))?;
    if !zone_data.bool("IsHiddenZone").unwrap_or(false) {
        return Err(RuleError::bad_request("目标区域不是隐藏区域"));
    }
    let zones = detail
        .table("GameConst")
        .and_then(|constant| constant.list("PortalZones"))
        .ok_or_else(|| RuleError::internal("隐藏区域索引表缺失"))?;
    let index = (0..zones.len())
        .find(|&index| zones.str(index) == Some(target))
        .ok_or_else(|| RuleError::bad_request("隐藏区域未登记到传送区域表"))?;
    const HIDDEN_ZONE_NUMBER: [(&str, i64); 13] = [
        ("zone_portal_normal_1", 4001),
        ("zone_portal_revival_3", 4002),
        ("zone_portal_travel_1", 4003),
        ("zone_portal_end_1", 4004),
        ("zone_portal_normal_2", 4005),
        ("zone_portal_normal_3", 4006),
        ("zone_portal_normal_4", 4007),
        ("zone_portal_normal_5", 4008),
        ("zone_portal_normal_6", 4009),
        ("zone_portal_revival_4", 4010),
        ("zone_portal_revival_5", 4011),
        ("zone_portal_end_2", 4012),
        ("zone_portal_end_3", 4013),
    ];
    let source_zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("当前来源区域无效"))?;
    let source_position = player
        .pointer("/cursor/position")
        .cloned()
        .filter(Value::is_object)
        .ok_or_else(|| RuleError::bad_request("当前来源位置无效"))?;
    let target_key = HIDDEN_ZONE_NUMBER
        .get(index)
        .filter(|(zone_id, _)| *zone_id == target)
        .map(|(_, number)| *number)
        .ok_or_else(|| RuleError::internal("隐藏区域键映射无效"))?;
    let target_floor = target
        .strip_prefix("zone_portal_normal_")
        .and_then(|value| value.parse::<i64>().ok())
        .or_else(|| {
            target
                .strip_prefix("zone_portal_end_")
                .and_then(|value| value.parse().ok())
        })
        .or_else(|| {
            target
                .strip_prefix("zone_portal_revival_")
                .and_then(|value| value.parse().ok())
        })
        .or_else(|| {
            target
                .strip_prefix("zone_portal_travel_")
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(1);
    let layout_index = match target {
        super::super::sarkaz_rescue::TERMINAL_ZONE => 5,
        "zone_portal_end_1" | "zone_portal_end_2" => 4,
        id if id.starts_with("zone_portal_revival_") => 0,
        _ => (seed(now, "rogue_4", &format!("hidden|{choice}")) % 4) as usize,
    };
    let source_floor = if source_zone >= 1000 {
        state
            .get(&[
                "rlv2",
                "current",
                "map",
                "zones",
                &source_zone.to_string(),
                "id",
            ])
            .and_then(|value| {
                value
                    .as_str()
                    .and_then(|id| id.rsplit('_').next()?.parse::<i64>().ok())
            })
            .unwrap_or(target_floor)
    } else {
        source_zone.clamp(1, 7)
    };
    let source_floor = super::super::sarkaz_challenge::hidden_stage_floor(current, source_floor);
    let rng_seed = seed(
        now,
        "rogue_4",
        &format!("hidden-layout|{target}|{layout_index}"),
    );
    let generated = crate::rlv2::map::generate_rogue4_hidden_zone(
        detail,
        target,
        target_key,
        source_floor,
        rng_seed,
        layout_index,
    )
    .ok_or_else(|| RuleError::internal("隐藏区域地图生成失败"))?;
    let map = current
        .get_mut("map")
        .ok_or_else(|| RuleError::bad_request("当前地图缺失"))?;
    merge_generated_zones(map, &generated);
    let mut pushes = Vec::new();
    if target == "zone_portal_travel_1" {
        pushes.extend(super::super::sarkaz_story::enter_travel(state, pkg, current, now, target_key)?);
    } else if target == super::super::sarkaz_rescue::TERMINAL_ZONE {
        pushes.extend(super::super::sarkaz_era::enter_king(state, pkg, current, now, target_key)?);
    } else {
        crate::ext::ext_set(
            state,
            &["rlv2", "portal", "hidden", &target_key.to_string()],
            json!({"returnZone":source_zone,"returnPosition":source_position}),
        )?;
    }
    for y in 0..2 {
        crate::ext::ext_remove(
            state,
            &[
                "rlv2",
                "portal",
                "pinnedScenes",
                &target_key.to_string(),
                &(100 + y).to_string(),
            ],
        )?;
        if layout_index == 4 {
            crate::ext::ext_set(
                state,
                &[
                    "rlv2",
                    "portal",
                    "pinnedScenes",
                    &target_key.to_string(),
                    &(100 + y).to_string(),
                ],
                json!("scene_ro4_end2_enter"),
            )?;
        }
    }
    player["cursor"] = json!({"zone":target_key,"position":null});
    super::super::sarkaz_relics::hidden_rewards(state, pkg, detail, current, player, now)?;
    super::super::sarkaz_refresh::refresh_projection(state, pkg, current);
    let held = current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .map(|items| {
            items
                .values()
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let eligible = relics
        .iter()
        .filter(|id| !held.contains(id))
        .copied()
        .collect::<Vec<_>>();
    if eligible.is_empty() {
        return Ok(pushes);
    }
    let id = eligible[(rng_seed as usize) % eligible.len()];
    pushes.extend(super::super::battle_reward::grant_reward_item(
        state, pkg, "rogue_4", detail, player, current, &json!({"id":id,"count":1}), now,
    )?);
    if !player["zoneReward"].is_object() {
        player["zoneReward"] = json!({});
    }
    let rewards = player["zoneReward"].as_object_mut().expect("initialized zone rewards");
    let relic_rewards = rewards.entry("RELIC").or_insert_with(|| json!([]));
    if let Some(items) = relic_rewards.as_array_mut() {
        items.push(json!({"id":id,"count":1}));
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    let Some(map_id) = current["map"]["zones"][zone.to_string()]["id"].as_str() else {
        return Ok(false);
    };
    let theme = current["game"]["theme"].as_str();
    let caerula_hideout = map_id == "zone_7" && theme == Some("rogue_2");
    if (!map_id.starts_with("zone_portal_") && !caerula_hideout)
        || matches!(map_id, "zone_portal_travel_1" | super::super::sarkaz_rescue::TERMINAL_ZONE)
    {
        return Ok(false);
    }
    let Some(origin) = crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone.to_string()])
    else {
        return Err(RuleError::bad_request("隐藏区域缺少来源位置"));
    };
    player["cursor"] =
        json!({"zone":origin.get("returnZone"),"position":origin.get("returnPosition")});
    if caerula_hideout {
        run_counter_add(state, &["passedZones"], 1);
    } else if theme == Some(super::super::sarkaz_mechanics::THEME) {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, super::super::sarkaz_mechanics::THEME)
            .ok_or_else(|| RuleError::internal("萨卡兹内容包缺失"))?;
        super::super::sarkaz_relics::project_layers(pkg, &detail, current, player);
    }
    crate::ext::ext_remove(state, &["rlv2", "portal", "hidden", &zone.to_string()])?;
    Ok(true)
}

pub(in crate::rlv2) fn enter_caerula(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed: u64,
) -> Result<(), RuleError> {
    let source = player["cursor"]["zone"].as_i64().filter(|zone| (1..=6).contains(zone))
        .ok_or_else(|| RuleError::bad_request("当前无法进入绀碧摇篮"))?;
    let position = player["cursor"]["position"].as_object()
        .ok_or_else(|| RuleError::bad_request("当前来源位置无效"))?;
    let origin = json!({"returnZone": source, "returnPosition": position});
    let map = crate::rlv2::map::generate_rogue2_hidden_zone(detail, seed)
        .ok_or_else(|| RuleError::internal("绀碧摇篮关卡缺失"))?;
    super::super::caerula_progress::note_zone(state, current, 7)?;
    current["map"]["zones"]["7"] = map["zones"]["7"].clone();
    crate::ext::ext_set(state, &["rlv2", "portal", "hidden", "7"], origin)?;
    player["cursor"] = json!({"zone": 7, "position": null});
    Ok(())
}
