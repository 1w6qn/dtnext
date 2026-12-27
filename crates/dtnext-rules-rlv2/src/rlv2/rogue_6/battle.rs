//! 投影理想域战斗效果；禁出战名单以本场编队与战报的交集结算。
use dtnext_rules_core::prelude::*;
use crate::rlv2::{runes::Runes, runtime::pending::PendingQueue};
use super::super::*;
use std::collections::{BTreeMap, BTreeSet};

const BATTLE: &[&str] = &["rlv2", "battle"];
const THEME: &str = "rogue_6";
const TRADER: &str = "enemy_2153_shcan";

pub(in crate::rlv2) fn check_stage(pkg: &Package, stage: &str) -> RuleResult {
    RuleError::reject_if(
        stage.is_empty() || !pkg.rogue_detail(THEME).is_some_and(|detail| detail.dict_record("Stages", stage).is_some()),
        "当前黑流树海战斗不属于原包关卡",
    )
}

#[derive(Debug, Clone, Copy)]
pub(in crate::rlv2) struct ShopBattleFacts {
    escaped: bool,
    picked: i64,
    recovered: i64,
}

pub(in crate::rlv2) fn shop_battle_facts(
    report: &Value,
    matched_battle: bool,
    exits: &BTreeMap<String, i64>,
) -> ShopBattleFacts {
    use super::super::battle::simple_counter;
    let counter = |unit, key| matched_battle.then(|| simple_counter(report, unit, key)).flatten();
    let escaped = counter(TRADER, "enemy_shcan_exit").is_some_and(|n| n > 0)
        || exits.get(TRADER).is_some_and(|n| *n > 0);
    // 保险柜的 Aura.cnt 按等级为 1 或 2，SIMPLE 未携带等级，仅采用回执给出的数量。
    let picked = counter("trap_327_shchst", "trap_shchst_get").unwrap_or(0);
    let recovered = counter(TRADER, "trap_shchst_get").unwrap_or(0);
    ShopBattleFacts { escaped, picked, recovered }
}

fn recovery_limit(pkg: &Package) -> Option<i64> {
    let trader = pkg.list("enemy_database", "Enemies", TRADER)?.table(0)?.table("EnemyData")?;
    let skill = trader.list("Skills")?.find_by_str("PrefabKey", "Skill")?;
    let limit = skill.list("Blackboard")?.find_by_str("Key", "cnt_max")?.f32("Value")?;
    (limit > 0. && limit.fract() == 0.).then_some(limit as i64)
}

pub(in crate::rlv2) fn settle_shop_loot(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, outcome: &BattleOutcome, battle_id: &str,
) -> RuleResult {
    let facts = outcome.rogue_6().or_internal("商店战缺少结算记录")?.shop;
    let free_slots = if !outcome.played_out() {
        0
    } else if facts.escaped {
        let gold = player["property"]["gold"].i64_or_zero().clamp(0, 99);
        add_property_i64(player, "gold", -gold);
        facts.picked
    } else if facts.recovered > 0 {
        facts.picked + facts.recovered.min(recovery_limit(pkg).or_internal("坎诺特缺少保险柜回收上限")?)
    } else {
        facts.picked
    };
    let mut pending = PendingQueue::take(player);
    if let Some((pos, _)) = pending.find_kind("BATTLE_SHOP") {
        let goods = pending.as_mut_slice()[pos]["content"]["battleShop"]["goods"].as_array_mut()
            .or_internal("商店战缺少商品货架")?;
        let mut available: Vec<_> = goods.iter().enumerate()
            .filter_map(|(index, item)| (item["count"].i64_or_zero() > 0).then_some(index)).collect();
        let mut rng = super::reward_pools::rng(state, current, &format!("trader|{battle_id}"));
        let keep = (free_slots as usize).min(available.len());
        for start in 0..keep {
            let selected = start + rng_below(&mut rng, available.len() - start);
            available.swap(start, selected);
        }
        if keep == 0 {
            pending.remove_at(pos);
        } else {
            for &index in &available[keep..] {
                goods[index]["count"] = json!(0);
            }
        }
    }
    pending.install(player);
    Ok(())
}

pub(in crate::rlv2) fn close_shop(
    state: &mut PlayerState,
    current: &Value,
    zone: &str,
    node: &str,
    victory: bool,
) -> RuleResult {
    // 原店的战利品只保留在待办中。失败保护生效时也不能从上次离店的缓存恢复商品。
    for (key, area) in current["map"]["zones"].object_entries() {
        let Some(id) = area["id"].as_str() else { continue };
        for (index, cell) in area["nodes"].object_entries() {
            let here = key == zone && index == node;
            if !here && !(victory && matches!(cell["type"].as_i64(), Some(EV_SHOP | EV_BATTLE_SHOP))) {
                continue;
            }
            for branch in ["scrapShops", "scrapSoldAtShop", "storeroomShops"] {
                crate::ext::ext_remove(state, &["rlv2", "run", branch, key, index])?;
            }
            let path = ["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "content", "shop"];
            state.remove_value_with_delta(&path)?;
            if here {
                state.set_value(
                    &["rlv2", "current", "map", "zones", key, "nodes", index, "type"],
                    json!(super::super::event_kind::EMPTY_GLADE),
                )?;
                state.remove_value_with_delta(&["rlv2", "current", "map", "zones", key, "nodes", index, "stage"])?;
                state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "content", "kind"])?;
                state.set_value(&["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "state"], json!(2))?;
            }
        }
    }
    Ok(())
}

fn battle_runes(pkg: &Package, main: Option<&str>, utopia: Option<&str>) -> RuleResult<Vec<Value>> {
    let enemy = "enemy_attribute_mul";
    let ally = "char_attribute_mul";
    let mut runes = Runes::new(THEME);
    match utopia {
        Some("variation_7") => runes.global(
            "rogue_6_wooden_weather_7",
            &[
                ("value", 1.0),
                ("atk", 0.004),
                ("max_hp", 0.01),
                ("atk_max", 0.4),
                ("max_hp_max", 1.0),
            ],
        ),
        Some("variation_1") => {
            runes.attr(ally, &[("atk", 0.5)]);
            runes.prefab("char_ability_new", "rogue_6_wooden_weather_1", &[("damage_scale", 0.2)]);
        }
        Some("variation_2") => {
            runes.attr("char_skill_cost_mul", &[("scale", 0.6)]);
            runes.global("rogue_6_wooden_weather_2", &[("cooldown", 3.0)]);
        }
        Some("variation_3") => runes.global("rogue_6_wooden_weather_3", &[("ally_damage", 0.03), ("enemy_damage", 0.005)]),
        Some("variation_4") => runes.prefab(
            "char_ability_new",
            "rogue_6_wooden_weather_4",
            &[
                ("rogue_6_wooden_weather_4[real].attack_speed", 30.0),
                ("rogue_6_wooden_weather_4[down].attack_speed", -50.0),
            ],
        ),
        _ => {}
    }
    let Some(main) = main else { return Ok(runes.entries); };
    let row = super::effects::weather_row(pkg, "MainWeatherData", main).or_internal("主理念配置缺失")?;
    let family = row.nonempty_str("Type").or_internal("主理念类型缺失")?;
    let level = row.require_i64("Level")?;
    let text = row.require_str("FunctionDesc")?.replace('％', "%");
    let n = |label, unit| super::super::difficulty_effects::decimal_after(&text,label,unit);
    let pct = |label| n(label, "%").map(|value| value / 100.0);
    match family {
        "rogue_6_weather_1" => {
            if let (Some(atk), Some(hp)) = (pct("敌方攻击"), pct("，生命")) {
                runes.attr(enemy, &[("atk", atk), ("max_hp", hp)]);
            }
            // Keep the established stage-specific group projection. The native
            // description says "additional/more" but does not enumerate groups.
            if let Some(count) = [1, 2, 4].get(level.saturating_sub(1) as usize).filter(|_| level > 0) {
                for group in &["shsdgo", "shsdgo2", "shsdgo3", "shsdgo4"][..*count] {
                    runes.prefab("level_hidden_group_enable", group, &[]);
                }
            }
        }
        "rogue_6_weather_2" => {
            if let Some(speed) = pct("敌方移速") { runes.attr(enemy, &[("move_speed", speed)]); }
            if let Some(atk) = pct("干员攻击力降低") {
                runes.prefab("misc_add_env_system", "env_047_rogue6_storm", &[("atk", -atk)]);
            }
        }
        "rogue_6_weather_3" => {
            if let Some(freeze) = n("部署时冻结", "秒") {
                runes.prefab("char_ability_new", "rogue_6_frozen[limited][once]", &[("freeze", freeze)]);
            }
            if let (Some(interval), Some(cold)) = (n("秒，每", "秒"), n("为全体单位施加", "秒寒冷")) {
                runes.global("rogue_6_weather_3", &[("interval", interval), ("cold_duration", cold)]);
            }
        }
        "rogue_6_weather_4" => {
            if let Some(scale) = pct("受到的物理伤害提高") {
                runes.global("damage_scale[in][phy]", &[("damage_scale", 1.0 + scale)]);
            }
        }
        "rogue_6_weather_6" => {
            if let Some(ratio) = pct("部署后损失") {
                runes.global("rogue_6_char_loss_hp[max]", &[("hp_ratio", ratio)]);
            }
        }
        "rogue_6_weather_7" => {
            if let Some(rate) = pct("费用自然回复效率").filter(|rate| *rate > -1.0) {
                runes.attr("level_cost_increase_time_mul", &[("scale", 1.0 / (1.0 + rate))]);
            }
        }
        "rogue_6_weather_8" => {
            if let (Some(atk), Some(hp)) = (pct("我方单位攻击"), pct("，生命")) {
                runes.attr(ally, &[("atk", atk), ("max_hp", hp)]);
            }
        }
        "rogue_6_weather_10" if text.contains("我方形象不再可见") => {
            // Balck is the asset name, not camouflage.
            runes.prefab("char_ability_new", "rogue_3_SetSpineColorBalck", &[]);
        }
        _ => {}
    }
    Ok(runes.entries)
}

fn disable_marker(pkg: &Package) -> Option<&str> {
    pkg.rogue_module(THEME)?
        .table("GridZone")?
        .table("ModuleConsts")?.nonempty_str("SecretZoneDisableBuff")
}

fn squad_instances(squad: &Value) -> BTreeSet<String> {
    squad["slots"].array_items()
        .filter_map(|slot| slot["charInstId"].as_i64().filter(|id| *id > 0))
        .map(|id| id.to_string())
        .collect()
}

pub(in crate::rlv2) fn prepare(state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
    let mut snapshot = crate::ext::ext_get(state, BATTLE).or_internal("理想域缺少开战状态")?;
    let mut current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
    let stage = snapshot["stage"].as_str().or_bad_request("当前黑流战斗缺少关卡标识")?;
    let zone = snapshot["zone"].i64_or_zero();
    check_stage(pkg, stage)?;
    if let Some(away) = current["troop"]["expedition"].as_array() {
        let selected = squad_instances(squad);
        RuleError::reject_if(away.iter().filter_map(Value::as_str).any(|id| selected.contains(id)), "先行探索中的干员不能出战")?;
    }
    snapshot["relicSquad"] = json!(squad_instances(squad));
    let before = current["inventory"]["relic"].clone();
    super::super::rogue_6_relics::triggers::dynamic_layers(state, pkg, &mut current);
    if current["inventory"]["relic"] != before {
        state.set_value(&["rlv2", "current", "inventory", "relic"], &current["inventory"]["relic"])?;
    }
    let node = snapshot["node"].str_or_empty();
    let utopia = portal::utopia_variation(&current, zone);
    let weather = super::super::rogue_6_mechanics::active_weather(&current, zone);
    let hunt = snapshot["hunt"].as_bool() == Some(true);
    let main = if hunt { None } else { weather.main_at(node) };
    let mut runes = battle_runes(pkg, main, utopia)?;
    runes.extend(super::super::rogue_6_relics::triggers::floor_entry_runes(state, pkg));
    let stage = snapshot["stage"].str_or_empty();
    let island = !hunt && super::super::rogue_6_story::is_island(state, &zone.to_string(), node);
    runes.extend(super::super::rogue_6_story::battle_runes(state, pkg, &current, stage, island));
    runes.extend(super::super::rogue_6_difficulty::battle_runes(state, pkg, &current, zone)?);
    runes.extend(super::super::rogue_6_bands::battle_runes(pkg, &current));
    runes.extend(super::super::development::battle_runes(state, pkg));
    for buff in crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(&current)
        .bands_at("battle",false).filter(|buff| buff.key == "char_attribute_mul") {
        let attributes: Vec<_> = ["atk", "def", "max_hp"].into_iter()
            .filter_map(|key| Some((key, buff.num(key)?))).collect();
        runes.push(runes::encode(THEME, &buff.key, &[], &attributes));
    }
    if !runes.is_empty() {
        let mut player = current["player"].clone();
        let mut pending = PendingQueue::take(&mut player);
        let buffs = pending.get_mut(0)
            .and_then(|event| event.pointer_mut("/content/battle/unKeepBuff"))
            .and_then(Value::as_array_mut).or_internal("理想域战斗效果投影缺失")?;
        buffs.append(&mut runes);
        pending.install(&mut player);
        state.save_part("player", player)?;
    }
    if main.is_some() && weather.fertile_at(node) {
        snapshot["fertileHope"] = json!(true);
    }
    if utopia == Some("variation_8")
        && snapshot["stage"]
            .as_str()
            .is_some_and(|id| id.starts_with("ro6_duel_"))
    {
        let marker =
            disable_marker(pkg).or_internal("缺少乌托邦禁出战标识")?;
        let mut selected = Vec::new();
        let chars = &current["troop"]["chars"];
        for inst in squad_instances(squad) {
            let Some(ch) = chars.get(&inst) else { continue };
            if ch["charBuff"]
                .as_array()
                .is_some_and(|buffs| buffs.iter().any(|id| id.as_str() == Some(marker)))
            {
                return Err(RuleError::bad_request("该干员已在消耗螺旋出战过"));
            }
            selected.push(inst);
        }
        snapshot["duelSquad"] = json!(selected);
        crate::ext::ext_set(state, &["rlv2", "run", "duelDisableMarker"], json!(marker))?;
    }
    crate::ext::ext_set(state, BATTLE, snapshot)?;
    Ok(())
}

pub(in crate::rlv2) fn lock_deployed(
    state: &mut PlayerState,
    pkg: &Package,
    snapshot: &Value,
    deployed: &BTreeSet<String>,
) -> RuleResult {
    let squad = some_or!(snapshot["duelSquad"].as_array(), return Ok(()));
    let marker = disable_marker(pkg).or_internal("缺少乌托邦禁出战标识")?;
    for inst in squad.iter().filter_map(Value::as_str) {
        let ch = some_or!(state.get(&["rlv2", "current", "troop", "chars", inst]), continue);
        if !ch["charId"]
            .as_str()
            .is_some_and(|id| deployed.contains(id))
        {
            continue;
        }
        let mut buffs = ch["charBuff"].as_array().cloned().unwrap_or_default();
        if !buffs.iter().any(|id| id.as_str() == Some(marker)) {
            buffs.push(json!(marker));
            state.set_value(
                &["rlv2", "current", "troop", "chars", inst, "charBuff"],
                json!(buffs),
            )?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn clear_duel_locks(state: &mut PlayerState, current: &mut Value) -> RuleResult {
    let path = ["rlv2", "run", "duelDisableMarker"];
    let marker = some_or!(state.get_str(&[crate::ext::EXT, "rlv2", "run", "duelDisableMarker"]), return Ok(()));
    if let Some(chars) = current
        .pointer_mut("/troop/chars")
        .and_then(Value::as_object_mut)
    {
        for (inst, ch) in chars {
            if let Some(buffs) = ch["charBuff"].as_array_mut() {
                let before = buffs.len();
                buffs.retain(|id| id.as_str() != Some(marker.as_str()));
                if buffs.len() != before {
                    state.set_value(
                        &["rlv2", "current", "troop", "chars", inst, "charBuff"],
                        json!(buffs),
                    )?;
                }
            }
        }
    }
    crate::ext::ext_remove(state, &path)?;
    Ok(())
}
