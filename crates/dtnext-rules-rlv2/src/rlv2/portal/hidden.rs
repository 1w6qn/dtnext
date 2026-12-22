use dtnext_rules_core::prelude::*;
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

fn hidden_relic_candidates<'a>(pkg: &Package, detail: &Record<'a>) -> RuleResult<Vec<&'a str>> {
    let items = detail.list("Items").or_internal("missing Sarkaz item table")?;
    // 抽取依赖内容包原序，排除已持有收藏品时也要保留该顺序。
    let candidates = dtnext_data::record::key_values(Some(items)).filter_map(|(id, item)| {
        if pkg.enum_name("enum__Torappu_RoguelikeGameItemType", item.i64("Type")?) != Some("RELIC")
            || pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType", item.i64("SubType")?) != Some("SECRET")
            || item.bool("CanSacrifice") != Some(true)
        {
            return None;
        }
        (!id.is_empty()).then_some(id)
    }).collect::<Vec<_>>();
    RuleError::internal_if(candidates.is_empty(), "missing Sarkaz secret relic pool")?;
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
) -> RuleResult<Vec<Value>> {
    let source_zone = player["cursor"]["zone"].as_i64().or_bad_request("当前来源区域无效")?;
    let source_position = player
        .pointer("/cursor/position").cloned().filter(Value::is_object).or_bad_request("当前来源位置无效")?;
    {
        let mut saved = current["map"]["zones"].object_entries()
            .filter(|(_, row)| row.field_str("id") == Some(target));
        if let Some((key, _)) = saved.next() {
            RuleError::reject_if(saved.next().is_some(), "已存隐藏区域有歧义，未重建")?;
            let target_key = key.parse::<i64>().ok().or_bad_request("已存隐藏区域索引无效")?;
            let cursor = super::super::exploration::saved_floor_cursor(current, player, target_key, false)?
                .or_bad_request("已存隐藏区域无位置，未重建")?;
            if !matches!(target, "zone_portal_travel_1" | super::super::rogue_4_rescue::TERMINAL_ZONE) {
                crate::ext::ext_set(state, &["rlv2", "portal", "hidden", key],
                    json!({"returnZone":source_zone,"returnPosition":source_position}))?;
            }
            player["cursor"] = cursor;
            return Ok(Vec::new());
        }
    }
    let source_floor = if source_zone >= 1000 {
        current["map"]["zones"][source_zone.to_string()]["id"]
            .as_str()
            .and_then(|id| id.rsplit('_').next()?.parse::<i64>().ok()).or_internal("隐藏区域来源楼层缺失")?
    } else {
        source_zone.clamp(1, 7)
    };
    super::super::map::custom_floor_config(state, pkg, "rogue_4", source_floor, "萨卡兹隐藏地图")?;
    let mut relics = hidden_relic_candidates(pkg, detail)?;
    let zone_data = detail.dict_record("Zones", target).or_bad_request("隐藏区域不在内容包中")?;
    RuleError::reject_if(!zone_data.bool("IsHiddenZone").unwrap_or(false), "目标区域不是隐藏区域")?;
    let zones = detail
        .table("GameConst")
        .and_then(|constant| constant.list("PortalZones")).or_internal("隐藏区域索引表缺失")?;
    let index = (0..zones.len())
        .find(|&index| zones.str(index) == Some(target)).or_bad_request("隐藏区域未登记到传送区域表")?;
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
    let target_key = HIDDEN_ZONE_NUMBER
        .get(index)
        .filter(|(zone_id, _)| *zone_id == target)
        .map(|(_, number)| *number).or_internal("隐藏区域键映射无效")?;
    let layout_index = match target {
        super::super::rogue_4_rescue::TERMINAL_ZONE => 5,
        "zone_portal_end_1" | "zone_portal_end_2" => 4,
        id if id.starts_with("zone_portal_revival_") => 0,
        _ => (seed(now, "rogue_4", &format!("hidden|{choice}")) % 4) as usize,
    };
    let source_floor = super::super::rogue_4_challenge::hidden_stage_floor(current, source_floor);
    let rng_seed = seed(
        now,
        "rogue_4",
        &format!("hidden-layout|{target}|{layout_index}"),
    );
    let generated = crate::rlv2::map::generate_rogue_4_hidden_zone(
        detail,
        target,
        target_key,
        source_floor,
        rng_seed,
        layout_index,
    )
    .or_internal("隐藏区域地图生成失败")?;
    let map = current.get_mut("map").or_bad_request("当前地图缺失")?;
    merge_generated_zones(map, &generated);
    let mut pushes = Vec::new();
    let key = target_key.to_string();
    if target == "zone_portal_travel_1" {
        pushes.extend(super::super::rogue_4_story::enter_travel(state, pkg, current, now, target_key)?);
    } else if target == super::super::rogue_4_rescue::TERMINAL_ZONE {
        pushes.extend(super::super::rogue_4_era::enter_king(state, pkg, current, now, target_key)?);
    } else {
        crate::ext::ext_set(
            state,
            &["rlv2", "portal", "hidden", &key],
            json!({"returnZone":source_zone,"returnPosition":source_position}),
        )?;
    }
    for node in ["100", "101"] {
        let path = ["rlv2", "portal", "pinnedScenes", &key, node];
        if layout_index == 4 {
            crate::ext::ext_set(state, &path, json!("scene_ro4_end2_enter"))?;
        } else {
            crate::ext::ext_remove(state, &path)?;
        }
    }
    player["cursor"] = json!({"zone":target_key,"position":null});
    super::super::rogue_4_relics::hidden_rewards(state, pkg, detail, current, player, now)?;
    super::super::rogue_4_refresh::refresh_projection(state, pkg, current);
    relics.retain(|id| !has_relic(current, id));
    if relics.is_empty() {
        return Ok(pushes);
    }
    let id = relics[(rng_seed as usize) % relics.len()];
    pushes.extend(RunRewards::new(pkg, "rogue_4", detail, now).give(state, player, current, &id, 1)?);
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
) -> RuleResult<bool> {
    let map_id = some_or!(current["map"]["zones"][zone.to_string()]["id"].as_str(), return Ok(false));
    let theme = current["game"]["theme"].as_str();
    let rogue_2_hideout = map_id == "zone_7" && theme == Some("rogue_2");
    if (!map_id.starts_with("zone_portal_") && !rogue_2_hideout)
        || matches!(map_id, "zone_portal_travel_1" | super::super::rogue_4_rescue::TERMINAL_ZONE)
    {
        return Ok(false);
    }
    let origin = crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone.to_string()])
        .or_bad_request("隐藏区域缺少来源位置")?;
    player["cursor"] =
        json!({"zone":origin.get("returnZone"),"position":origin.get("returnPosition")});
    if rogue_2_hideout {
        run_counter_add(state, &["passedZones"], 1);
    } else if theme == Some(super::super::rogue_4_mechanics::THEME) {
        let detail = pkg.rogue_detail(super::super::rogue_4_mechanics::THEME).or_internal("萨卡兹内容包缺失")?;
        super::super::rogue_4_relics::project_layers(pkg, &detail, current, player);
    }
    crate::ext::ext_remove(state, &["rlv2", "portal", "hidden", &zone.to_string()])?;
    Ok(true)
}

pub(in crate::rlv2) fn require_rogue_2_layout(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
) -> RuleResult {
    if let Some(row) = current["map"]["zones"].get("7") {
        RuleError::reject_if(row.field_str("id") != Some("zone_7"), "已存绀碧摇篮区域不符，未重建")?;
        super::super::exploration::saved_floor_cursor(current, player, 7, false)?;
    } else {
        let floor = player["cursor"].field_i64("zone").filter(|zone| (1..=6).contains(zone))
            .or_bad_request("当前无法进入绀碧摇篮")?;
        super::super::map::custom_floor_config(state, pkg, "rogue_2", floor, "绀碧摇篮地图")?;
    }
    Ok(())
}

pub(in crate::rlv2) fn enter_rogue_2(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed: u64,
) -> RuleResult {
    let source = player["cursor"]["zone"].as_i64().filter(|zone| (1..=6).contains(zone))
        .or_bad_request("当前无法进入绀碧摇篮")?;
    let position = player["cursor"]["position"].as_object().or_bad_request("当前来源位置无效")?;
    let origin = json!({"returnZone": source, "returnPosition": position});
    require_rogue_2_layout(state, pkg, current, player)?;
    let existing = super::super::exploration::saved_floor_cursor(current, player, 7, false)?;
    if existing.is_none() {
        let map = crate::rlv2::map::generate_rogue_2_hidden_zone(detail, seed).or_internal("绀碧摇篮关卡缺失")?;
        super::super::rogue_2_progress::note_zone(state, current, 7)?;
        current["map"]["zones"]["7"] = map["zones"]["7"].clone();
    }
    crate::ext::ext_set(state, &["rlv2", "portal", "hidden", "7"], origin)?;
    player["cursor"] = existing.unwrap_or_else(|| json!({"zone": 7, "position": null}));
    Ok(())
}
