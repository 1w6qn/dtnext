pub(crate) mod archive;
pub(crate) mod exchange;
pub(crate) mod reward_pools;
pub(crate) mod surprise;
pub(crate) mod triggers;

use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use crate::*;
use std::collections::{BTreeMap, BTreeSet};

const THEME: &str = "rogue_6";
pub(crate) const EXHAUSTED_POOL_RELIC: &str = "rogue_6_relic_legacy_1";
pub(crate) const HUNT_MARK: &str = "rogue_6_relic_cargo_12";
pub(crate) const SOURCE_KEY: &str = "rogue_6_relic_cargo_13";
pub(crate) const HUNT_MARK_EVENT: &[&str] = &["rlv2", "run", "huntMarkBattle"];
pub(crate) const UNLOCKS: &[&str] = &["rlv2", "run", "relicUnlocks"];

pub(crate) fn base_id(id: &str) -> &str {
    if id.starts_with("rogue_6_relic_legacy_") {
        if let Some((base, suffix)) = id.rsplit_once('_') {
            if matches!(suffix, "a" | "b" | "c") {
                return base;
            }
        }
    }
    id
}

pub(crate) fn instances(current: &Value) -> impl Iterator<Item = (&str, &Value)> {
    current["inventory"]["relic"].object_entries()
        .map(|(slot, item)| (slot.as_str(), item))
}

pub(crate) fn buffs(pkg: &Package, current: &Value, key: &str) -> Vec<RelicBuff> {
    instances(current)
        .filter(|(_, item)| item["used"].as_bool() != Some(true))
        .filter_map(|(_, item)| item["id"].as_str())
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter(|buff| buff.key == key)
        .collect()
}

fn archive<'a>(detail: &Record<'a>) -> Option<Record<'a>> {
    detail.table("ArchiveComp")?.table("Relic")
}

pub(crate) fn random_pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
) -> Vec<String> {
    let unlocked = crate::ext::ext_get(state, UNLOCKS);
    let owned: BTreeSet<_> = instances(current)
        .filter_map(|(_, row)| row["id"].as_str().map(base_id))
        .collect();
    let unlocked: Option<BTreeSet<_>> = unlocked
        .as_ref()
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(Value::as_str).collect());
    let catalog = some_or!(archive(detail).and_then(|row| row.list("Relic")), return Vec::new());
    let mut pool: Vec<_> = (0..catalog.len())
        .filter_map(|i| catalog.table(i)?.str("Key"))
        .filter(|id| {
            !owned.contains(base_id(id))
                && *id != EXHAUSTED_POOL_RELIC
                && !id.starts_with("rogue_6_relic_final_")
                && !id.starts_with("rogue_6_start_")
                && !matches!(
                    *id,
                    "rogue_6_relic_cargo_10"
                        | "rogue_6_relic_cargo_11"
                        | HUNT_MARK
                        | SOURCE_KEY
                        | "rogue_6_relic_cargo_14"
                        | "rogue_6_relic_cargo_20"
                        | "rogue_6_relic_cargo_22"
                        | "rogue_6_relic_artifact_2"
                        | "rogue_6_relic_artifact_4"
                        | "rogue_6_relic_fight_30"
                        | "rogue_6_relic_fight_11"
                        | "rogue_6_relic_fight_18"
                        | "rogue_6_relic_fight_19"
                        | "rogue_6_relic_legacy_141"
                )
                && unlocked.as_ref().is_none_or(|set| set.contains(id))
        })
        .filter(|id| {
            detail.dict_record("Items", id).is_some_and(|item| item.i64("Type") == Some(9))
        })
        .map(str::to_owned)
        .collect();
    pool.sort_unstable();
    pool.dedup();
    pool
}

pub(crate) fn exhausted_pool_relic(detail: &Record<'_>, current: &Value) -> Option<String> {
    let catalog = archive(detail)?.list("Relic")?;
    // 区分收藏品被抽完与归档、道具或效果表缺行。
    let items: BTreeMap<_, _> = key_values(Some(detail.list("Items")?)).collect();
    let definitions: BTreeMap<_, _> = key_values(Some(detail.list("Relics")?)).collect();
    if items.get(EXHAUSTED_POOL_RELIC)?.i64("Type") != Some(9) {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut drawables = false;
    for index in 0..catalog.len() {
        let id = catalog.table(index)?.nonempty_str("Key")?;
        let item = items.get(id)?;
        let effect = definitions.get(id)?;
        let kind = item.i64("Type")?;
        if !ids.insert(id)
            || item.str("Id") != Some(id)
            || effect.str("Id") != Some(id)
            || effect.list("Buffs").is_none_or(|buffs| buffs.is_empty())
        {
            return None;
        }
        drawables |= id != EXHAUSTED_POOL_RELIC && kind == 9;
    }
    if !drawables || !ids.contains(EXHAUSTED_POOL_RELIC) {
        return None;
    }
    (instances(current)
        .filter(|(_, item)| item["id"].as_str() == Some(EXHAUSTED_POOL_RELIC))
        .count()
        < 100)
        .then(|| EXHAUSTED_POOL_RELIC.to_owned())
}

pub(crate) fn add_char_buff(operator: &mut Value, id: &str) -> bool {
    let mut buffs = operator["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|buff| buff.as_str() == Some(id)) {
        buffs.push(json!(id));
        operator["charBuff"] = json!(buffs);
        return true;
    }
    false
}

pub(crate) fn gain(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    RunRewards::new(pkg, THEME, detail, now).give(state, player, current, id, 1)
}

pub(crate) fn store(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<Option<String>> {
    let id = crate::rogue_6_difficulty::relic_variant(pkg, current, base_id(id)).unwrap_or(id);
    let copies = instances(current)
        .filter(|(_, row)| row["id"].as_str().map(base_id) == Some(base_id(id)))
        .count();
    if id.is_empty() || copies >= if id == EXHAUSTED_POOL_RELIC { 100 } else { 1 } {
        return Ok(None);
    }
    if relic_buffs(pkg, THEME, id).is_none() {
        return Err(RuleError::internal(format!("黑流树海收藏品缺少定义：{id}")));
    }
    gain_exploration_relic(state, pkg, current, THEME, id, now)?;
    triggers::init_layer(pkg, current, id);
    crate::rogue_6_relic_archive::mark_attained(state, pkg, current, id, now)?;
    Ok(Some(id.to_owned()))
}

pub(crate) fn apply_effect(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
    effect: &RelicBuff,
) -> RuleResult<Vec<Value>> {
    let mut pushes = Vec::new();
    match effect.key.as_str() {
        "scrap_fill_up" => {
            if let Some(id) = effect.text("id") {
                let len = current["module"]["scrap"]["inventory"]
                    .as_object()
                    .map_or(0, Map::len) as i64;
                let limit = current["module"]["scrap"]["limit"].i64_or_zero();
                for _ in 0..limit.saturating_sub(len).clamp(0, 100) {
                    pushes.extend(scrap::gain(state, pkg, current, &id, now)?);
                }
            }
        }
        "rand_gain_char_buff" => {
            let Some(marker) = effect
                .text("char_buff_list")
                .filter(|id| detail.dict_record("CharBuffData", id).is_some())
            else {
                return Ok(pushes);
            };
            let mut candidates: Vec<_> = current["troop"]["chars"].object_entries()
                .filter(|(_, char)| char["type"].as_str() != Some(crate::mercenary::STATE))
                .map(|(inst, _)| inst.clone())
                .collect();
            candidates.sort_unstable();
            let count = effect.num("count").unwrap_or(0.) as usize;
            let assigned: Vec<_> = pick_n(
                crate::random::draw(state, current, "rogue_6.relic-bind", id)?,
                &candidates,
                count,
            )
            .into_iter()
            .filter(|inst| add_char_buff(&mut current["troop"]["chars"][inst], &marker))
            .collect();
            if !assigned.is_empty() {
                pushes.push(push::relic_assigned(id, assigned));
            }
            if current["troop"].is_object() {
                state.save_part("troop", &current["troop"])?;
            }
            mark_used(current, id);
        }
        "immediate_zone_clear" => {
            if let Some(types) = effect.text("node") {
                let zone = player["cursor"]["zone"].i64_or_zero();
                let revealed = reveal_node_types(&mut current["map"]["zones"][zone.to_string()], &types);
                if revealed > 0 {
                    scrap::on_nodes_revealed(current, revealed)?;
                    super::bands::on_zone_revealed(state, pkg, current, player, zone, &current["map"])?;
                    state.save_part("map", &current["map"])?;
                }
            }
        }
        _ => {}
    }
    Ok(pushes)
}

fn reveal_node_types(zone: &mut Value, types: &str) -> i64 {
    let mut revealed = 0;
    if let Some(nodes) = zone["nodes"].as_object_mut() {
        for node in nodes.values_mut() {
            let matches = types.split(',').any(|kind| match kind {
                "BATTLE_SHOP" => matches!(node["type"].as_i64(), Some(8 | 4096)),
                "SCRAP_SHOP" => node["type"].as_i64() == Some(crate::shop::ROGUE_6_SCRAP_SHOP),
                _ => false,
            });
            if matches && node["visibility"].as_i64() != Some(0) {
                node["visibility"] = json!(0);
                revealed += 1;
            }
        }
    }
    revealed
}

pub(crate) fn mark_used(current: &mut Value, id: &str) {
    if let Some(row) = current["inventory"]["relic"]
        .as_object_mut()
        .into_iter()
        .flat_map(Map::values_mut)
        .find(|row| row["id"].as_str() == Some(id))
    {
        row["used"] = json!(true);
    }
}

fn recruit_marker(pkg: &Package, id: &str) -> Option<String> {
    relic_buffs(pkg, THEME, id)?
        .iter()
        .find(|effect| effect.key == "next_recruit_upgrade_char_buff")?
        .text("char_buff")
}

fn upgrade_marker(id: &str) -> Option<String> {
    let ordinal = id.strip_prefix("rogue_6_relic_assign_")?.parse::<i64>().ok()?;
    (1..=8).contains(&ordinal).then(|| format!("rogue_6_from_relic_{ordinal}"))
}

pub(crate) fn assignment_markers(pkg: &Package, id: &str) -> impl Iterator<Item = String> {
    relic_buffs(pkg, THEME, id)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|effect| match effect.key.as_str() {
            "rand_gain_char_buff" => effect.text("char_buff_list"),
            "next_recruit_upgrade_char_buff" => effect.text("char_buff"),
            _ => None,
        })
        .chain(upgrade_marker(id))
}

pub(crate) fn bind_recruit(
    pkg: &Package,
    current: &mut Value,
    ticket_id: &str,
    upgraded: bool,
    operator: &mut Value,
    inst: &str,
    pushes: &mut Vec<Value>,
) {
    let mut notify = |id: &str| pushes.push(push::relic_assigned(id, [inst]));
    if upgraded && ticket_id.ends_with("_from_relic") {
        let source = instances(current)
            .filter_map(|(_, row)| row["id"].as_str())
            .filter_map(|id| {
                let marker = upgrade_marker(id)?;
                relic_buffs(pkg, THEME, id)?.iter().any(|effect| {
                    effect.key == "immediate_reward"
                        && effect.text("id").as_deref() == Some(ticket_id)
                }).then_some((id.to_owned(), marker))
            })
            .next();
        if let Some((id, marker)) = source {
            if add_char_buff(operator, &marker) {
                notify(&id);
            }
            mark_used(current, &id);
        }
    }
    let effects: Vec<_> = instances(current)
        .filter_map(|(_, row)| {
            if row["used"].as_bool() == Some(true) {
                return None;
            }
            let id = row["id"].as_str()?;
            let marker = recruit_marker(pkg, id)?;
            Some((id.to_owned(), marker))
        })
        .collect();
    for (id, marker) in effects {
        if add_char_buff(operator, &marker) {
            notify(&id);
        }
        mark_used(current, &id);
    }
}

pub(crate) fn grant_effect(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    count: i64,
    now: i64,
    salt: &str,
) -> RuleResult<Vec<Value>> {
    let rewards = RunRewards::new(pkg, THEME, detail, now).from_effect();
    if !id.starts_with("pool_") {
        return rewards.give(state, player, current, id, count);
    }
    let mut rng = SeededRng::new(crate::random::draw(state, current, "rogue_6.effect", salt)?);
    let mut pushes = Vec::new();
    for _ in 0..count {
        let item = reward_pools::draw(state, pkg, detail, current, id, &mut rng)?;
        pushes.extend(rewards.give(state, player, current, &item, 1)?);
    }
    Ok(pushes)
}

pub(crate) fn reward_bonus(pkg: &Package, current: &Value, item: &str) -> Vec<i64> {
    crate::buffs::reward_percentages(&buffs(pkg, current, "up_reward"), item, |mask| {
        mask == Some("battle")
    })
}

fn rarity(detail: &Record<'_>, id: &str) -> Option<i64> {
    detail.dict_record("Items", base_id(id))?.enum_value("Rarity")
}

pub(crate) fn shop_price(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    id: &str,
    price: i64,
) -> Option<i64> {
    let kind = roguelike_item_type(detail, id)?;
    let rarity = match rarity(detail, id)? {
        4 => "SUPER_RARE",
        3 => "RARE",
        _ => "NORMAL",
    };
    let ratio = buffs(pkg, current, "shop_discount_item")
        .into_iter()
        .filter(|buff| {
            buff.label_value("type") == Some(kind)
                && buff.text("rarity").as_deref() == Some(rarity)
        })
        .filter_map(|buff| buff.num("ratio"))
        .fold(1., |acc, ratio| acc * ratio.clamp(0., 1.));
    Some(((price as f64) * ratio).ceil() as i64)
}
