//! 黑流树海收藏品：随机池、入手效果与服务端消费的常驻效果。
use super::reward_pools;
use super::super::*;
use crate::rlv2::pools::PoolKind;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

pub(in crate::rlv2) mod triggers;
pub(in crate::rlv2) mod surprise;

const THEME: &str = "rogue_6";
const FALLBACK: &str = "rogue_6_relic_legacy_1";
pub(in crate::rlv2) const HUNT_MARK: &str = "rogue_6_relic_cargo_12";
pub(in crate::rlv2) const SOURCE_KEY: &str = "rogue_6_relic_cargo_13";
pub(in crate::rlv2) const HUNT_MARK_EVENT: &[&str] = &["rlv2", "run", "huntMarkBattle"];
pub(in crate::rlv2) const UNLOCKS: &[&str] = &["rlv2", "run", "relicUnlocks"];

pub(in crate::rlv2) fn base_id(id: &str) -> &str {
    if id.starts_with("rogue_6_relic_legacy_") {
        if let Some((base, suffix)) = id.rsplit_once('_') {
            if matches!(suffix, "a" | "b" | "c") {
                return base;
            }
        }
    }
    id
}

pub(in crate::rlv2) fn instances(current: &Value) -> impl Iterator<Item = (&str, &Value)> {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(slot, item)| (slot.as_str(), item))
}

pub(in crate::rlv2) fn buffs(pkg: &Package, current: &Value, key: &str) -> Vec<RelicBuff> {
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

pub(in crate::rlv2) fn random_pool(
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
    let Some(catalog) = archive(detail).and_then(|row| row.list("Relic")) else {
        return Vec::new();
    };
    let mut pool: Vec<_> = (0..catalog.len())
        .filter_map(|i| catalog.table(i)?.str("Key"))
        .filter(|id| {
            !owned.contains(base_id(id))
                && *id != FALLBACK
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
            super::super::scrap::row(detail, "Items", id).is_some_and(|item| item.i64("Type") == Some(9))
        })
        .map(str::to_owned)
        .collect();
    pool.sort_unstable();
    pool.dedup();
    pool
}

// 观测权重按来源独立保存；内容包、编目快照与去重仍是实际发放边界。
type ObservedPools = BTreeMap<&'static str, Vec<(&'static str, usize)>>;
static POOLS: OnceLock<ObservedPools> = OnceLock::new();

fn candidates(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    code: &str,
) -> Vec<(String, usize)> {
    let available = random_pool(state, detail, current);
    let definitions = POOLS.get_or_init(|| {
        // The static lookup borrows its unescaped keys and IDs from the embedded JSON.
        serde_json::from_str(include_str!("relics/pools.json"))
            .expect("embedded RL06 collectible pool data")
    });
    let Some(rows) = definitions.get(code) else {
        return available.into_iter().map(|id| (id, 1)).collect();
    };
    if reward_pools::uses_rarity(state) {
        let weights = reward_pools::relic(code).unwrap_or(&[1; 3]);
        let ids: BTreeSet<_> = rows.iter().filter_map(|(suffix, _)| {
            let id = format!("rogue_6_{suffix}");
            let id = base_id(&id);
            available.binary_search_by(|candidate| candidate.as_str().cmp(id))
                .ok().map(|index| available[index].as_str())
        }).collect();
        return ids.into_iter().map(|id| {
            let weight = reward_pools::rarity_weight(weights, rarity(detail, id));
            (id.to_owned(), weight)
        }).collect();
    }
    rows.iter()
        .filter_map(|(suffix, weight)| {
            let id = format!("rogue_6_{suffix}");
            available
                .binary_search(&id)
                .is_ok()
                .then_some((id, *weight))
        })
        .collect()
}

pub(in crate::rlv2) fn pool_indices(
    state: &mut PlayerState,
    rng: &mut SeededRng,
    ids: &[String],
    detail: &Record<'_>,
    code: &str,
    count: usize,
    config: Option<&RunPoolConfig>,
) -> Vec<usize> {
    let fallback = || [1; 3];
    if !reward_pools::uses_rarity(state)
        || reward_pools::relic(code).is_none()
        || config.is_some_and(|cfg| ids.iter().any(|id| cfg.weight(PoolKind::ItemRelic, id).is_some()))
    {
        return pool_pick_indices(rng, ids, count, config, PoolKind::ItemRelic);
    }
    let weights = reward_pools::relic(code).copied().unwrap_or_else(fallback);
    let weights = ids.iter()
        .map(|id| reward_pools::rarity_weight(&weights, rarity(detail, id)))
        .collect();
    let mut picks = reward_pools::picks(rng, weights, count);
    picks.sort_unstable();
    picks
}

pub(in crate::rlv2) fn draw(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    code: &str,
    now: i64,
    salt: &str,
    count: usize,
) -> Vec<String> {
    let mut choices = candidates(state, detail, current, code);
    let mut rng = SeededRng::new(seed(now, THEME, salt));
    let mut selected = Vec::new();
    for _ in 0..count.min(16) {
        let total = choices.iter().map(|(_, weight)| weight).sum();
        let mut roll = rng_below(&mut rng, total);
        let Some(index) = choices.iter().position(|(_, weight)| {
            if roll < *weight {
                true
            } else {
                roll -= *weight;
                false
            }
        }) else {
            break;
        };
        selected.push(choices.remove(index).0);
    }
    selected
}

pub(in crate::rlv2) fn pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    code: &str,
) -> Vec<String> {
    candidates(state, detail, current, code)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

pub(in crate::rlv2) fn fallback(current: &Value) -> Option<String> {
    (instances(current)
        .filter(|(_, item)| item["id"].as_str() == Some(FALLBACK))
        .count()
        < 100)
        .then(|| FALLBACK.to_owned())
}

pub(in crate::rlv2) fn add_char_buff(operator: &mut Value, id: &str) -> bool {
    let mut buffs = operator["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|buff| buff.as_str() == Some(id)) {
        buffs.push(json!(id));
        operator["charBuff"] = json!(buffs);
        return true;
    }
    false
}

pub(in crate::rlv2) fn gain(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let id = super::super::blackstream_difficulty::relic_variant(pkg, current, base_id(id)).unwrap_or(id);
    let copies = instances(current)
        .filter(|(_, row)| row["id"].as_str().map(base_id) == Some(base_id(id)))
        .count();
    if id.is_empty() || copies >= if id == FALLBACK { 100 } else { 1 } {
        return Ok(Vec::new());
    }
    if relic_buffs(pkg, THEME, id).is_none() {
        return Err(RuleError::internal(format!("黑流树海收藏品缺少定义：{id}")));
    }
    gain_exploration_relic(state, pkg, current, THEME, id, now)?;
    triggers::init_layer(pkg, current, id);
    super::super::blackstream_relic_archive::mark_attained(state, pkg, current, id, now)?;
    let mut pushes = Vec::new();
    for (index, effect) in relic_buffs(pkg, THEME, id)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        match effect.key.as_str() {
            "immediate_reward" => {
                if let (Some(item), Some(count)) = (effect.text("id"), effect.num("count")) {
                    let salt = format!("relic|{id}|{copies}|{index}");
                    pushes.extend(grant_effect(
                        state,
                        pkg,
                        detail,
                        current,
                        player,
                        &item,
                        count as i64,
                        now,
                        &salt,
                    )?);
                }
            }
            "scrap_fill_up" => {
                if let Some(id) = effect.text("id") {
                    let len = current["module"]["scrap"]["inventory"]
                        .as_object()
                        .map_or(0, Map::len) as i64;
                    let limit = current["module"]["scrap"]["limit"].as_i64().unwrap_or(0);
                    for _ in 0..limit.saturating_sub(len).clamp(0, 100) {
                        pushes.extend(scrap::gain(state, pkg, current, &id, now)?);
                    }
                }
            }
            "rand_gain_char_buff" => {
                let Some(marker) = effect
                    .text("char_buff_list")
                    .filter(|id| scrap::row(detail, "CharBuffData", id).is_some())
                else {
                    continue;
                };
                let mut candidates: Vec<_> = current["troop"]["chars"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, char)| char["type"].as_str() != Some(super::super::mercenary::STATE))
                    .map(|(inst, _)| inst.clone())
                    .collect();
                candidates.sort_unstable();
                let count = effect.num("count").unwrap_or(0.) as usize;
                let assigned: Vec<_> = pick_n(
                    seed(now, THEME, &format!("relic-bind|{id}")),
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
                    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
                }
                mark_used(current, id);
            }
            "immediate_zone_clear" => {
                if let Some(types) = effect.text("node") {
                    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0).to_string();
                    if reveal_node_types(&mut current["map"]["zones"][zone], &types) {
                        state.set_value(&["rlv2", "current", "map"], current["map"].clone())?;
                    }
                }
            }
            _ => {}
        }
    }
    triggers::dynamic_layers(state, pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn reveal_node_types(zone: &mut Value, types: &str) -> bool {
    let mut changed = false;
    if let Some(nodes) = zone["nodes"].as_object_mut() {
        for node in nodes.values_mut() {
            let matches = types.split(',').any(|kind| match kind {
                "BATTLE_SHOP" => matches!(node["type"].as_i64(), Some(8 | 4096)),
                "SCRAP_SHOP" => node["type"].as_i64() == Some(super::super::shop::RL06_SCRAP_SHOP),
                _ => false,
            });
            if matches && node["visibility"].as_i64() != Some(0) {
                node["visibility"] = json!(0);
                changed = true;
            }
        }
    }
    changed
}

pub(in crate::rlv2) fn mark_used(current: &mut Value, id: &str) {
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

pub(in crate::rlv2) fn assigned_on_recruit(
    pkg: &Package,
    before: &Value,
    after: &Value,
    buff: &str,
) -> bool {
    // bind_recruit 发完专属提示后会把对应藏品标为已使用。
    instances(after)
        .filter(|(slot, row)| {
            row["used"].as_bool() == Some(true)
                && before["inventory"]["relic"][*slot]["used"].as_bool() != Some(true)
        })
        .filter_map(|(_, row)| row["id"].as_str())
        .any(|id| {
            id.strip_prefix("rogue_6_relic_assign_").is_some_and(|ordinal| {
                buff.strip_prefix("rogue_6_from_relic_") == Some(ordinal)
            }) || recruit_marker(pkg, id).as_deref() == Some(buff)
        })
}

pub(in crate::rlv2) fn bind_recruit(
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
                let ordinal = id
                    .strip_prefix("rogue_6_relic_assign_")?
                    .parse::<i64>()
                    .ok()?;
                ((1..=8).contains(&ordinal)
                    && relic_buffs(pkg, THEME, id)?.iter().any(|effect| {
                        effect.key == "immediate_reward"
                            && effect.text("id").as_deref() == Some(ticket_id)
                    }))
                .then_some((id.to_owned(), ordinal))
            })
            .next();
        if let Some((id, ordinal)) = source {
            if add_char_buff(operator, &format!("rogue_6_from_relic_{ordinal}")) {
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

pub(in crate::rlv2) fn grant_effect(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    count: i64,
    now: i64,
    salt: &str,
) -> Result<Vec<Value>, RuleError> {
    let mut pushes = Vec::new();
    if count <= 0 {
        return Ok(pushes);
    }
    if id.starts_with("pool_") {
        for n in 0..count.min(20) {
            let draw = format!("{salt}|{n}");
            let reward = match id {
                "pool_treasure" | "pool_small_gift" | "drop_extra_pool" | "pool_boss" => {
                    self::draw(state, detail, current, id, now, &draw, 1)
                        .pop()
                        .or_else(|| fallback(current))
                }
                _ => scrap::draw_scrap_pool(state, pkg, id, now, &draw),
            };
            if let Some(reward) = reward {
                pushes.extend(grant_reward_item(
                    state,
                    pkg,
                    THEME,
                    detail,
                    player,
                    current,
                    &json!({
                        "id":reward,"count":1
                    }),
                    now,
                )?);
            }
        }
    } else {
        let repeat_ticket = roguelike_item_type(pkg, detail, id)
            .is_some_and(|kind| matches!(kind.as_str(), "RECRUIT_TICKET" | "UPGRADE_TICKET"));
        if repeat_ticket {
            for _ in 0..count.min(20) {
                gain_recruit_ticket(state, pkg, player, current, id, now)?;
            }
        } else {
            pushes.extend(grant_reward_item(
                state,
                pkg,
                THEME,
                detail,
                player,
                current,
                &json!({
                    "id":id,"count":count
                }),
                now,
            )?);
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn reward_bonus(pkg: &Package, current: &Value, item: &str) -> Vec<i64> {
    buffs(pkg, current, "up_reward")
        .into_iter()
        .filter(|buff| {
            buff.text("id").as_deref() == Some(item)
                && buff.text("mask").as_deref() == Some("battle")
        })
        .filter_map(|buff| Some((buff.num("up")? * 100.).round() as i64))
        .collect()
}

pub(in crate::rlv2) fn rarity(detail: &Record<'_>, id: &str) -> i64 {
    scrap::row(detail, "Items", base_id(id))
        .and_then(|row| row.i64("Rarity"))
        .unwrap_or(2)
}

pub(in crate::rlv2) fn shop_price(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    id: &str,
    price: i64,
) -> i64 {
    let Some(kind) = roguelike_item_type(pkg, detail, id) else {
        return price;
    };
    let rarity = match rarity(detail, id) {
        4 => "SUPER_RARE",
        3 => "RARE",
        _ => "NORMAL",
    };
    let ratio = buffs(pkg, current, "shop_discount_item")
        .into_iter()
        .filter(|buff| {
            buff.text("type").as_deref() == Some(kind.as_str())
                && buff.text("rarity").as_deref() == Some(rarity)
        })
        .filter_map(|buff| buff.num("ratio"))
        .fold(1., |acc, ratio| acc * ratio.clamp(0., 1.));
    ((price as f64) * ratio).ceil() as i64
}

pub(in crate::rlv2) fn encounter_pool(stem: &str, choice: &str) -> &'static str {
    match stem
        .strip_prefix("ro6_")
        .or_else(|| choice.strip_prefix("choice_ro6_"))
    {
        Some(name) if name.starts_with("bat5") => "node_incident_lake_fairy_direct",
        Some(name) if name.starts_with("res5") => "node_incident_knock_lever",
        Some(name) if name.starts_with("normal4") => {
            "node_incident_praised_shadow_random_collectible"
        }
        _ => "",
    }
}
