//! Hidden-area return commits the exact recorded origin. Concrete constructors
//! retain their native map IDs and topic-specific reveal/reward rules.
use dtnext_rules_core::prelude::*;

mod rogue_2 {
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) fn require_rogue_2_layout(
        state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
    ) -> RuleResult {
        rogue_2_entry_cursor(state, pkg, current, player).map(|_| ())
    }

    fn rogue_2_entry_cursor(
        state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
    ) -> RuleResult<Option<Value>> {
        if let Some(row) = current["map"]["zones"].get("7") {
            RuleError::reject_if(row.field_str("id") != Some("zone_7"), "已存绀碧摇篮区域不符，未重建")?;
            let cursor = crate::rlv2::exploration::saved_floor_cursor(current, player, 7, false)?;
            if !crate::rlv2::rogue_2_story::hidden_zone_completed(current) {
                return Ok(cursor);
            }
        }
        let floor = player["cursor"].field_i64("zone").filter(|zone| (1..=6).contains(zone))
            .or_bad_request("当前无法进入绀碧摇篮")?;
        crate::rlv2::map::floor_config(state, pkg, "rogue_2", floor, "绀碧摇篮地图")?;
        Ok(None)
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
        let existing = rogue_2_entry_cursor(state, pkg, current, player)?;
        if existing.is_none() {
            let (map, truth) = crate::rlv2::map::generate_rogue_2_hidden_zone(
                &crate::rlv2::catalog::loaded(pkg)?.columns, detail, seed,
            ).or_internal("绀碧摇篮关卡缺失")?;
            crate::ext::ext_set(state, &["rlv2", "truth", "7"], truth)?;
            crate::rlv2::rogue_2_progress::note_zone(state, current, 7)?;
            current["map"]["zones"]["7"] = map["zones"]["7"].clone();
        }
        crate::ext::ext_set(state, &["rlv2", "portal", "hidden", "7"], origin)?;
        player["cursor"] = existing.unwrap_or_else(|| json!({"zone": 7, "position": null}));
        Ok(())
    }
}
mod rogue_4 {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;

    pub(super) const NONRETURNING_TERMINAL: &str = crate::rlv2::rogue_4_rescue::TERMINAL_ZONE;

    fn hidden_relic_candidates<'a>(detail: &Record<'a>) -> RuleResult<Vec<&'a str>> {
        let items = detail.list("Items").or_internal("missing Sarkaz item table")?;
        // 抽取依赖内容包原序，排除已持有收藏品时也要保留该顺序。
        let candidates = dtnext_data::record::key_values(Some(items)).filter_map(|(id, item)| {
            if content::item_type_name(&item) != Some("RELIC")
                || item.enum_name("SubType", "enum__Torappu_RoguelikeGameItemSubType") != Some("SECRET")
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
                let cursor = crate::rlv2::exploration::saved_floor_cursor(current, player, target_key, false)?
                    .or_bad_request("已存隐藏区域无位置，未重建")?;
                if !matches!(target, "zone_portal_travel_1" | crate::rlv2::rogue_4_rescue::TERMINAL_ZONE) {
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
        crate::rlv2::map::floor_config(state, pkg, "rogue_4", source_floor, "萨卡兹隐藏地图")?;
        let mut relics = hidden_relic_candidates(detail)?;
        let zone_data = detail.dict_record("Zones", target).or_bad_request("隐藏区域不在内容包中")?;
        RuleError::reject_if(!zone_data.require_bool("IsHiddenZone")?, "目标区域不是隐藏区域")?;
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
            crate::rlv2::rogue_4_rescue::TERMINAL_ZONE => 5,
            "zone_portal_end_1" | "zone_portal_end_2" => 4,
            id if id.starts_with("zone_portal_revival_") => 0,
            _ => (random::keyed(state, current, "rogue_4", &format!("hidden|{target}|{choice}")) % 4) as usize,
        };
        let source_floor = crate::rlv2::rogue_4_challenge::hidden_stage_floor(current, source_floor);
        let rng_seed = random::keyed(
            state, current, "rogue_4",
            &format!("hidden-layout|{target}|{layout_index}"),
        );
        let generated = crate::rlv2::map::generate_rogue_4_hidden_zone(&crate::rlv2::catalog::loaded(pkg)?.columns,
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
            pushes.extend(crate::rlv2::rogue_4_story::enter_travel(state, pkg, current, target_key)?);
        } else if target == crate::rlv2::rogue_4_rescue::TERMINAL_ZONE {
            pushes.extend(crate::rlv2::rogue_4_era::enter_king(state, pkg, current, target_key)?);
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
        crate::rlv2::rogue_4_relics::hidden_rewards(state, pkg, detail, current, player, now)?;
        crate::rlv2::rogue_4_refresh::refresh_projection(state, pkg, current);
        relics.retain(|id| !has_relic(current, id));
        if relics.is_empty() {
            return Ok(pushes);
        }
        let roll = random::keyed(state, current, "sarkaz-hidden-relic", target);
        let id = relics[(roll % relics.len() as u64) as usize];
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
}
pub(in crate::rlv2) use rogue_2::{enter_rogue_2, require_rogue_2_layout};
pub(in crate::rlv2) use rogue_4::enter_hidden;

pub(in crate::rlv2) fn leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    let map_id = some_or!(current["map"]["zones"][zone.to_string()]["id"].as_str(), return Ok(false));
    let theme = current["game"]["theme"].as_str();
    let rules = theme.and_then(super::super::exploration::policy::for_theme).map(|rules| &rules.portal);
    let hidden_alias = rules.is_some_and(|rules| (rules.hidden_alias)(map_id));
    if (!map_id.starts_with("zone_portal_") && !hidden_alias)
        || matches!(map_id, "zone_portal_travel_1" | rogue_4::NONRETURNING_TERMINAL)
    {
        return Ok(false);
    }
    let origin = crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone.to_string()]);
    player["cursor"] = match origin {
        Some(origin) => json!({"zone":origin["returnZone"],"position":origin["returnPosition"]}),
        None => super::trace_origin(player, zone)
            .or_bad_request("隐藏区域缺少来源位置")?,
    };
    if let Some(rules) = rules {
        (rules.after_hidden)(state, pkg, current, player)?;
    }
    crate::ext::ext_remove(state, &["rlv2", "portal", "hidden", &zone.to_string()])?;
    Ok(true)
}
