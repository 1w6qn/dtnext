use super::layout::{Layout, make_zones, next_zone_key, sky_subtypes};
use super::reveal::{reveal_feature, reveal_nodes};
use super::*;

fn choice_zone(choice: &str) -> Option<(&'static str, Layout)> {
    match choice {
        "choice_ro5_portal1_2"
        | "choice_ro5_portal2_3"
        | "choice_ro5_portal3_3"
        | "choice_ro5_portal4_3"
        | "choice_ro5_portal5_3"
        | "choice_ro5_portal6_3"
        | "choice_ro5_res5a_4"
        | "choice_ro5_res5a_5"
        | "choice_ro5_rest1_10"
        | "choice_ro5_rest2_10"
        | "choice_ro5_rest3_10"
        | "choice_ro5_rest4_10"
        | "choice_ro5_spband_23"
        | "choice_ro5_spband_28"
        | "choice_ro5_spband_41"
        | "choice_ro5_spband_44" => Some(("zone_sky_1", Layout::Feishi)),
        "choice_ro5_portalboss_3" => Some(("zone_sky_2", Layout::Jinxi)),
        "choice_ro5_portalcopper_3" => Some(("zone_sky_3", Layout::Feishi)),
        _ => None,
    }
}

pub(crate) fn entry_supported(choice: &str) -> bool {
    choice_zone(choice).is_some()
}

fn apply_entry_buffs(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    return_zone: i64,
    ap_item: &str,
    zone: &mut Value,
    rng: &mut SeededRng,
) -> RuleResult<i64> {
    let relics: BTreeSet<_> = current["inventory"]["relic"].as_object()
        .into_iter().flat_map(|all| all.values())
        .filter_map(|relic| relic["id"].as_str()).collect();
    let mut ap = 0_i64;
    let source_zone = format!("zone_{return_zone}");
    for id in relics {
        let used = ["rlv2", "run", "sky", "entryRewards", id];
        let already_used = crate::ext::ext_get(state, &used).is_some();
        let mut consumed = false;
        for buff in relic_buffs(pkg, "rogue_5", id).into_iter().flatten() {
            if buff.text("zone_from").is_some_and(|id| id != source_zone) {
                continue;
            }
            let count = buff.num("count").unwrap_or(1.) as i64;
            match (buff.key.as_str(), buff.text("id")) {
                ("secret_into_reward", Some(item)) if item == ap_item => {
                    ap = ap.saturating_add(count);
                }
                ("secret_into_reward_once", Some(item)) if !already_used => {
                    if item == ap_item {
                        ap = ap.saturating_add(count);
                        consumed = true;
                    } else {
                        consumed |= reveal_feature(pkg, &item, zone, rng);
                    }
                }
                _ => {}
            }
        }
        if consumed {
            crate::ext::ext_set_i64(state, &used, 1)?;
        }
    }
    Ok(ap)
}

pub(crate) fn enter(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
) -> RuleResult {
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_5"), "岁兽残识仅适用于岁的界园志异")?;
    let (zone_id, layout) = if choice == rogue_5_mechanics::WHISTLE {
        let destination = relic_buffs(pkg, "rogue_5", choice).into_iter().flatten()
            .find(|buff| buff.key == "portal_teleport")
            .and_then(|buff| buff.text("zone_id"));
        match destination.as_deref() {
            Some("zone_sky_1") => ("zone_sky_1", Layout::Feishi),
            _ => return Err(RuleError::internal("镇陵哨的岁兽残识入口配置无效")),
        }
    } else {
        choice_zone(choice).or_bad_request("该选项不是岁兽残识入口")?
    };
    let return_cursor = player.get("cursor").cloned().or_bad_request("当前来源位置无效")?;
    let return_zone = return_cursor["zone"].as_i64().or_bad_request("当前来源区域无效")?;
    RuleError::reject_if(is_zone(current, return_zone), "当前已在岁兽残识")?;
    let sky = current.pointer("/module/sky").or_bad_request("当前对局没有岁兽残识模块")?;
    let entries = crate::ext::ext_get_i64(state, &["rlv2", "run", "skyEntries"]).unwrap_or(0);
    let first_visit = sky["zones"].as_object().is_none_or(Map::is_empty) && entries == 0;
    let zone_key = next_zone_key(current, sky, zone_id)?;
    let key = zone_key.to_string();
    let module = sky_module(pkg).or_internal("岁兽残识模块数据缺失")?;
    let constants = module.table("ModuleConsts");
    let ap_item = sky_ap_item(&module).or_bad_request("原包缺少岁兽残识行动点物品")?;
    let meta_path = ["rlv2", "run", "sky", "maps", &key];
    let (mut sky_zone, meta) = match (
        current.pointer(&zone_path(zone_key)).cloned(),
        zone_meta(state, zone_key),
    ) {
        (Some(zone), Some(meta)) if current["map"]["zones"].get(&key).is_some() => (zone, meta),
        (None, None) if current["map"]["zones"].get(&key).is_none() => {
            // zone_sky_3 is a native Zones row but is not a GameConst.PortalZones entry.
            detail.dict_record("Zones", zone_id).or_bad_request("原包没有该岁兽残识区域")?;
            crate::map::floor_config(state, pkg, "rogue_5", return_zone, "岁兽残识地图")?;
            let columns = constants.and_then(|record| record.i64("SkyMaxColumns")).filter(|n| *n > 0)
                .or_bad_request("原包缺少岁兽残识列数")?;
            let subtypes = sky_subtypes(pkg, &module);
            let challenge = current["game"]["predefined"].str_or_empty();
            let mut rng = SeededRng::new(random::keyed(state, current, "sky-map", zone_id));
            let (zone, map, meta) = make_zones(zone_id, zone_key, layout, columns, challenge, detail, &subtypes, &mut rng)?;
            current["map"]["zones"][&key] = map;
            crate::ext::ext_set(state, &meta_path, meta.clone())?;
            (zone, meta)
        }
        _ => return Err(RuleError::bad_request("已有岁兽残识地图、模块或入场记录不完整，未重建")),
    };
    let origin = meta["origin"].as_i64().or_internal("岁兽残识起点缺失")?;
    let revealed_before = current.pointer(&zone_path(zone_key)).map_or(0, revealed);
    let (bonus, reveal) = crate::training_effects::sky_bonus(state, current);
    let mut rng = SeededRng::new(random::keyed(
        state, current, "sky-entry", &format!("{choice}|{zone_id}|{entries}"),
    ));
    let growth = if first_visit {
        use crate::development::{effects::{self, Effect}, run_nodes};
        effects::amount(pkg, "rogue_5", run_nodes(state, "rogue_5").as_ref(), Effect::FirstSkyAp, None)
    } else { 0 };
    let ap = stored_ap(current, ap_item)
        .saturating_add(bonus).saturating_add(growth)
        .saturating_add(apply_entry_buffs(state, pkg, current, return_zone, ap_item, &mut sky_zone, &mut rng)?);
    let path = ["rlv2", "run", "sky", "copperReveal"];
    if let Some(count) = crate::ext::ext_get(state, &path).and_then(|value| value.as_u64()) {
        reveal_nodes(&mut sky_zone, None, count as usize, &mut rng);
        crate::ext::ext_remove(state, &path)?;
    }
    if reveal {
        reveal_nodes(&mut sky_zone, None, 1, &mut rng);
    }
    if bonus > 0 {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "trainingSkyBonus"], 1)?;
    }
    run_counter_add(state, &["skyUnlockedNodes"], revealed(&sky_zone) - revealed_before);
    sky_zone["ap"] = json!(ap);
    current["module"]["sky"]["zones"][&key] = sky_zone;
    crate::ext::ext_set(state, ENTRY, return_cursor)?;
    player["cursor"] = json!({"zone":zone_key,"position":{"x":origin / 100,"y":origin % 100}});
    run_counter_add(state, &["skyEntries"], 1);
    rogue_5_battle::on_enter_sky(pkg, current);
    Ok(())
}
