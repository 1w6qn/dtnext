//! 萨卡兹藏品的服务端触发。战斗属性本身由客户端按藏品和 layer 投影。
use dtnext_rules_core::prelude::*;
use crate::rlv2::buffs::{BuffSet, Phase, Stack};
use super::super::*;

const THEME: &str = super::super::rogue_4_mechanics::THEME;
const GOLD: &str = "rogue_4_gold";
const EXP: &str = "rogue_4_exp";
const BATTLE_MASK: i64 = 1 | 2 | 4 | 262_144 | 134_217_728;
// 萨卡兹档案未列出成员。这里按黑流树海档案 2026-10-25 的观测名单，
// 仅保留国服 2.7.91 物品表中名称和叙述均可唯一对应的藏品，等权抽取。
const SMALL_GIFT_CANDIDATES: &[&str] = &[
    "rogue_4_relic_legacy_30",
    "rogue_4_relic_legacy_56",
    "rogue_4_relic_legacy_62",
    "rogue_4_relic_legacy_66",
    "rogue_4_relic_legacy_68",
    "rogue_4_relic_legacy_71",
    "rogue_4_relic_legacy_74",
    "rogue_4_relic_legacy_80",
    "rogue_4_relic_legacy_83",
    "rogue_4_relic_legacy_86",
    "rogue_4_relic_legacy_89",
    "rogue_4_relic_legacy_90",
    "rogue_4_relic_legacy_91",
    "rogue_4_relic_legacy_92",
    "rogue_4_relic_legacy_102",
    "rogue_4_relic_legacy_106",
    "rogue_4_relic_legacy_109",
    "rogue_4_relic_legacy_113",
    "rogue_4_relic_legacy_117",
    "rogue_4_relic_legacy_125",
    "rogue_4_relic_legacy_131",
    "rogue_4_relic_legacy_137",
    "rogue_4_relic_legacy_143",
    "rogue_4_relic_legacy_147",
    "rogue_4_relic_legacy_179",
];

fn effects(pkg: &Package, current: &Value, key: &str) -> Vec<(String, RelicBuff)> {
    super::super::content::slot_effects(pkg, current, THEME, &[key])
}

fn count(buff: &RelicBuff, key: &str) -> i64 {
    buff.num(key).unwrap_or(0.0) as i64
}

fn configured(buff: &RelicBuff) -> RuleResult<(&str, i64)> {
    let id = buff.label_value("id").filter(|id| !id.is_empty())
        .or_internal("萨卡兹藏品效果缺少物品编号")?;
    let amount = buff.num("count").filter(|value| value.fract() == 0.0)
        .or_internal("萨卡兹藏品效果数量缺失或不是整数")?;
    Ok((id, amount as i64))
}

fn newest_slot(current: &Value, id: &str) -> Option<String> {
    current["inventory"]["relic"]
        .as_object()?
        .iter()
        .filter(|(_, relic)| {
            relic["id"].as_str() == Some(id) && relic["used"].as_bool() != Some(true)
        })
        .max_by_key(|(slot, _)| {
            slot.strip_prefix("r_")
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0)
        })
        .map(|(slot, _)| slot.clone())
}

fn bump_layer(current: &mut Value, slot: &str, buff: &RelicBuff, delta: i64) {
    if delta <= 0 {
        return;
    }
    let relic = &mut current["inventory"]["relic"][slot];
    let before = relic["layer"]
        .as_i64()
        .unwrap_or_else(|| count(buff, "init"));
    let max = buff.num("max").map_or(i64::MAX, |max| max as i64).max(0);
    relic["layer"] = json!(before.saturating_add(delta).clamp(0, max));
}

pub(in crate::rlv2) fn on_gain(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let slot = some_or!(newest_slot(current, id), return Ok(Vec::new()));
    let buffs = relic_buffs(pkg, THEME, id)
        .ok_or_else(|| RuleError::internal(format!("萨卡兹藏品 {id} 效果配置缺失或无效")))?;
    let base = content::base_relic_id(pkg, THEME, id);
    if current["game"]["mode"].as_str() == Some("NORMAL") {
        run_counter_add(state, &["sarkaz", "relics", base], 1);
    }
    if let Some(init) = buffs
        .iter()
        .filter(|buff| buff.key.starts_with("layer_"))
        .find_map(|buff| buff.num("init"))
    {
        current["inventory"]["relic"][&slot]["layer"] = json!(init as i64);
    }
    super::super::training_effects::apply_granted_recruits(state, pkg, THEME, id, &mut current["troop"])?;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("relic-gain|{slot}|{base}")));
    let mut pushes = Vec::new();
    for buff in buffs {
        if buff.key == "count_a_to_b" && buff.text("id_b").as_deref() == Some("rogue_4_shield") {
            let (key, leave) = match buff.text("id_a").as_deref() {
                Some("rogue_4_hp") => ("current", 1),
                Some("rogue_4_hpmax") => ("max", 0),
                _ => continue,
            };
            let value = player["property"]["hp"][key].i64_or_zero();
            let transfer = value.saturating_sub(leave).max(0);
            add_property_i64(player, "shield", transfer);
            player["property"]["hp"][key] = json!(value.saturating_sub(transfer).max(1));
            continue;
        }
        if !matches!(buff.key.as_str(), "immediate_reward" | "immediate_cost" | "item_cover_set") {
            continue;
        }
        let (item, amount) = configured(&buff)?;
        if amount == 0 {
            continue;
        }
        match buff.key.as_str() {
            "immediate_reward" => {
                pushes.extend(grant_configured(
                    state, pkg, detail, current, player, item, amount, now, &mut rng,
                )?);
            }
            // 原分队从背包移除，组合变体本身已提供两个分队效果。
            "immediate_cost" if item == id => {
                if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
                    relics.remove(&slot);
                }
            }
            "item_cover_set" if item == "rogue_4_hp" => {
                player["property"]["hp"] = json!({"current":amount,"max":amount});
            }
            _ => {}
        }
    }
    rogue_4_mechanics::refresh_fragment_weights(pkg, current)?;
    rogue_4_mechanics::update_troop_weights(state, pkg, current)?;
    project_layers(pkg, detail, current, player);
    super::super::rogue_4_refresh::refresh_projection(state, pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn project_layers(
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &Value,
) {
    let zone = player["cursor"]["zone"].i64_or_zero();
    let hidden = current["map"]["zones"][zone.to_string()]["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("zone_portal_"));
    let mut held_by_type = std::collections::BTreeMap::new();
    if let Some(relics) = current["inventory"]["relic"].as_object() {
        for item in relics.values().filter(|item| item["used"] != true) {
            if let Some(kind) = item["id"]
                .as_str()
                .and_then(|id| detail.dict_record("Items", id))
                .and_then(|row| row.enum_name("SubType", "enum__Torappu_RoguelikeGameItemSubType"))
            {
                *held_by_type.entry(kind).or_insert(0_i64) += 1;
            }
        }
    }
    for (slot, buff) in effects(pkg, current, "layer_relic_owned") {
        let count = buff
            .text("sub_type")
            .and_then(|kind| held_by_type.get(kind.as_str()).copied())
            .unwrap_or(0);
        let layer = count
            .saturating_mul(buff.num("scale").unwrap_or(1.0) as i64)
            .clamp(0, buff.num("max").unwrap_or(i64::MAX as f64) as i64);
        current["inventory"]["relic"][&slot]["layer"] = json!(layer);
    }
    for (slot, _) in effects(pkg, current, "layer_portal_change_layer") {
        current["inventory"]["relic"][&slot]["layer"] = json!(if hidden { 0 } else { -1 });
    }
}

fn grant_configured(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    count: i64,
    now: i64,
    rng: &mut SeededRng,
) -> RuleResult<Vec<Value>> {
    let items = match id {
        "pool_sacrifice_n" | "pool_sacrifice_r" => {
            let rarity = if id.ends_with("_r") { 3 } else { 2 };
            super::super::rogue_4_mechanics::reward_candidates(pkg, current, rarity, count.max(0) as usize, rng)?
        }
        "pool_fragment_3" | "pool_fragment_4" | "pool_fragment_5" => {
            let kind = match id {
                "pool_fragment_3" => super::super::rogue_4_mechanics::INSPIRATION,
                "pool_fragment_4" => super::super::rogue_4_mechanics::WISH,
                _ => super::super::rogue_4_mechanics::IDEA_TYPE,
            };
            (0..count.max(0))
                .map(|_| {
                    let id = super::super::rogue_4_mechanics::random_fragment(pkg, Some(kind), rng)
                        .or_internal("藏品奖励的思绪池为空")?;
                    Ok(json!({"id":id,"count":1}))
                })
                .collect::<RuleResult<Vec<_>>>()?
        }
        "pool_remix_band" => {
            let variants = detail.records("Relics").filter_map(|row| row.str("Key"))
                .filter(|id| id.starts_with("rogue_4_band_22_"))
                .collect::<Vec<_>>();
            if let Some(id) = variants.get(rng_below(rng, variants.len())) {
                add_inventory_relic(current, id, now);
                return on_gain(state, pkg, detail, current, player, id, now);
            }
            return Ok(Vec::new());
        }
        "pool_small_gift" => {
            let mut candidates = rogue_4_mechanics::relic_candidates(pkg, current, 2..=3)?;
            candidates.retain(|id| SMALL_GIFT_CANDIDATES.contains(id));
            (0..(count.max(0) as usize).min(candidates.len()))
                .map(|_| {
                    let index = rng_below(rng, candidates.len());
                    json!({"id":candidates.swap_remove(index),"count":1})
                })
                .collect()
        }
        // 诡谲断章的魂灵之谜由隐区入口发放。
        "pool_portal_relic" => return Ok(Vec::new()),
        _ => vec![json!({"id":id,"count":count})],
    };
    let mut pushes = Vec::new();
    for item in items {
        pushes.extend(RunRewards::new(pkg, THEME, detail, now).item(state, player, current, &item)?);
    }
    Ok(pushes)
}

fn grant_effects(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    buffs: impl Iterator<Item = RelicBuff>,
    now: i64,
    rng: &mut SeededRng,
) -> RuleResult {
    for buff in buffs {
        let (id, count) = configured(&buff)?;
        if count != 0 {
            grant_configured(state, pkg, detail, current, player, id, count, now, rng)?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn node_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    node_type: i64,
    now: i64,
    event: i64,
) -> RuleResult {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("node|{event}")));
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type);
    let node_matches = |buff: &RelicBuff| {
        buff.text("node").is_some_and(|types| {
            types.split(',').any(|kind| {
                Some(kind) == node || (kind == "NOBAT" && node_type != 0 && node_type & BATTLE_MASK == 0)
            })
        })
    };
    let actual_weight = super::super::rogue_4_mechanics::total_weight(current);
    let conditional = effects(pkg, current, "condition_node_into_reward")
        .into_iter()
        .filter(|(_, buff)| {
            buff.num("condition_fragments_total_weight") == Some(1.0)
                // LOWER 以黑板 threshold 为下限。游戏文案为负荷大于 20。
                && buff.text("condition").as_deref() == Some("LOWER")
                && buff.num("condition_count").is_some_and(|min| actual_weight as f64 >= min)
        });
    let buffs = effects(pkg, current, "node_into_reward")
        .into_iter()
        .chain(conditional)
        .map(|(_, buff)| buff)
        .filter(node_matches);
    grant_effects(state, pkg, detail, current, player, buffs, now, &mut rng)
}

pub(in crate::rlv2) fn floor_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    floor: i64,
    now: i64,
) -> RuleResult {
    let zone = format!("zone_{floor}");
    let mut rng = SeededRng::new(seed(now, THEME, &format!("floor|{floor}")));
    let (returns, ordinary): (Vec<_>, Vec<_>) = effects(pkg, current, "zone_into_reward")
        .into_iter()
        .filter(|(_, buff)| buff.text("zone").as_deref() == Some(zone.as_str()))
        .partition(|(_, buff)| count(buff, "trader_return") > 0);
    grant_effects(
        state, pkg, detail, current, player,
        ordinary.into_iter().map(|(_, buff)| buff), now, &mut rng,
    )?;
    if returns.is_empty() {
        return Ok(());
    }

    // 离队保留摇铃，消耗它的效果。展示项引用实际入包的思绪实例。
    let costs = effects(pkg, current, "zone_into_cost");
    let mut fragments = Vec::new();
    for (slot, buff) in returns {
        if !costs.iter().any(|(source, cost)| {
            source == &slot && count(cost, "trader_return") > 0
                && cost.text("zone").as_deref() == Some(zone.as_str())
                && cost.text("id").as_deref() == current["inventory"]["relic"][&slot]["id"].as_str()
                && count(cost, "count") == 1
        }) {
            return Err(RuleError::internal("驮兽离队缺少对应的藏品消耗"));
        }
        let (id, amount) = configured(&buff)?;
        if amount <= 0 {
            return Err(RuleError::internal("驮兽离队奖励数量无效"));
        }
        for _ in 0..amount {
            let inst = super::mechanics::add_fragment(state, pkg, current, id, now)?;
            fragments.push(json!({"id":id,"count":1,"instId":inst}));
        }
        current["inventory"]["relic"][slot]["used"] = json!(true);
    }
    player["traderReturn"] = json!({"FRAGMENT":fragments});
    state.save_part("module", &current["module"])?;
    Ok(())
}

pub(in crate::rlv2) fn hidden_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> RuleResult {
    project_layers(pkg, detail, current, player);
    let zone = player["cursor"]["zone"].i64_or_zero();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("hidden|{zone}")));
    let buffs = effects(pkg, current, "secret_into_reward")
        .into_iter()
        .map(|(_, buff)| buff);
    grant_effects(state, pkg, detail, current, player, buffs, now, &mut rng)
}

/// Use this same eligibility for reward calculation and one-time consumption.
pub(in crate::rlv2) fn applicable_inspiration<'a>(
    pkg: &'a Package, id: &str, node_type: i64,
) -> Option<Record<'a>> {
    let row = super::super::difficulty_effects::module_row(pkg, THEME, "Fragment", "FragmentBuffData", id)?;
    (row.nonempty_str("ItemId") == Some(id) && node_type > 0 && row.enum_value("MaskType")? & node_type != 0)
        .then_some(row)
}

/// Inspiration is a one-battle source kept in the fragment module, not an inventory relic.
pub(in crate::rlv2) fn inspiration_reward_percent(
    pkg: &Package, current: &Value, node_type: i64, currency: &str,
) -> Option<i64> {
    let id = current["module"]["fragment"]["currInspiration"].field_str("id")?;
    let row = applicable_inspiration(pkg, id, node_type)?;
    let label = match currency {
        "rogue_4_exp" => "下次战斗获得的指挥经验",
        GOLD => "下次战斗掉落的源石锭",
        _ => return None,
    };
    let text = row.nonempty_str("Desc")?.replace('％', "%");
    if !text.starts_with(label) { return None; }
    let percent = super::super::difficulty_effects::number_after(&text, label, "%").filter(|n| *n > 0)?;
    let mut effect = RelicBuff::scalar("up_reward", "up", percent as f64 / 100.0);
    effect.entries.push(("id".into(), None, Some(currency.into())));
    let mut effects = BuffSet::default();
    effects.push(Phase::AfterBattle.name(), effect);
    effects.amount(Phase::AfterBattle.name(), "up_reward", "up", Stack::First)
        .map(|ratio| (ratio * 100.0).round() as i64)
}

fn resource_bonuses(pkg: &Package, current: &Value, id: &str) -> Vec<i64> {
    let zone = current["player"]["cursor"]["zone"].i64_or_zero();
    let hidden = current["map"]["zones"][zone.to_string()]["type"].as_str() == Some("SP")
        || (zone > 8
            && current["map"]["zones"][zone.to_string()]["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("zone_portal_")));
    effects(pkg, current, "up_reward")
        .into_iter()
        .map(|(_, buff)| buff)
        .filter(|buff| {
            buff.text("id").as_deref() == Some(id)
                && buff
                    .text("mask")
                    .is_none_or(|mask| mask.split(',').any(|mask| mask.trim() == "battle"))
                && ((count(buff, "portal_only") == 0 && count(buff, "portal_only ") == 0) || hidden)
        })
        .filter_map(|buff| {
            buff.num("up")
                .filter(|value| value.is_finite() && *value > -1.0)
        })
        .map(|value| (value * 100.0).round() as i64)
        .collect()
}

pub(in crate::rlv2) fn battle_exp_bonus(pkg: &Package, current: &Value) -> Vec<i64> {
    resource_bonuses(pkg, current, EXP)
}

const BOX_IDS: [&str; 3] = ["trap_757_skzbox", "trap_759_skzwyx", "trap_758_skzmbx"];

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BattleFacts {
    pub maze_exits: i64,
    boxes: [i64; 3],
    thorns: i64,
    trader_died: bool,
    machines_escaped: i64,
    trader_escaped: i64,
    pub(in crate::rlv2) exit_damage: i64,
}

// EnemyStatKey 没有敌人等级。缺失 leftHp 时使用内容包基础等级的目标价值。
fn life_point_reduce(pkg: &Package, enemy: &str) -> Option<i64> {
    let levels = pkg.list("enemy_database", "Enemies", enemy)?;
    let loss = levels.table(0)?.table("EnemyData")?.table("LifePointReduce")?;
    if !loss.bool("MDefined")? { return None; }
    Some(loss.i64("MValue")?.max(0))
}

pub(in crate::rlv2) fn battle_facts(pkg: &Package, report: &Value, matched_battle: bool) -> BattleFacts {
    let stats = &report["battleData"]["stats"];
    let info = &stats["extraBattleInfo"];
    let count_key = |key: &str| {
        info.get(key)
            .and_then(Value::as_i64)
            .or_else(|| {
                info.as_array()?.iter().find_map(|entry| {
                    (entry["Key"].as_str() == Some(key))
                        .then(|| entry["Value"].as_i64())
                        .flatten()
                })
            })
            .unwrap_or(0)
            .max(0)
    };
    let mut facts = BattleFacts {
        boxes: BOX_IDS.map(|id| {
            count_key(&format!("KILL_COUNT,{id}")).max(count_key(&format!("SIMPLE,{id},{id}")))
        }),
        thorns: count_key("SIMPLE,trap_760_skztzs,killed"),
        trader_died: count_key("SIMPLE,trap_764_skzshp,killed") > 0,
        ..Default::default()
    };
    let needs_damage = !stats["leftHp"].as_i64().is_some_and(|left| left >= 0);
    for row in stats["enemyStats"].array_items() {
        let key = &row["Key"];
        if key["counterType"].as_i64() != Some(2) && key["counterType"] != "REACH_EXIT" {
            continue;
        }
        let count = row["Value"].i64_or_zero().max(0);
        if needs_damage {
            let loss = key["enemyId"].as_str()
                .and_then(|id| life_point_reduce(pkg, id))
                .unwrap_or(1);
            facts.exit_damage = facts.exit_damage.saturating_add(count.saturating_mul(loss));
        }
        match key["enemyId"].as_str() {
            Some("enemy_2063_skzlch") => facts.maze_exits = facts.maze_exits.saturating_add(count),
            Some("enemy_2069_skzbox" | "enemy_2070_skzfbx") => {
                facts.machines_escaped = facts.machines_escaped.saturating_add(count);
            }
            Some("enemy_2084_skzcan") => {
                facts.trader_escaped = facts.trader_escaped.saturating_add(count);
            }
            _ => {}
        }
    }
    if matched_battle {
        if let Some(exits) = super::super::battle::simple_counter(
            report, "enemy_2063_skzlch", "rogue_disaster_envoy_reach_exit",
        ) {
            // The general enemy report and this original action describe the same exit.
            facts.maze_exits = exits;
        }
    }
    facts
}

pub(in crate::rlv2) fn battle_boxes(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    stage: &str,
    battle_seed: u64,
) -> RuleResult<Value> {
    if super::super::rogue_4_challenge::id(current) == Some(12) {
        return super::super::rogue_4_challenge::battle_boxes(current, pkg, stage, battle_seed);
    }
    let boost = if super::super::rogue_4_era::prosperity(current) { 2.0 } else { 1.0 };
    super::super::battle::roll_chests(&crate::rlv2::catalog::loaded(pkg)?.chests, detail, stage, &mut SeededRng::new(battle_seed), boost, false)
}

fn chest_gold(
    pkg: &Package, current: &Value, outcome: &super::super::battle::BattleOutcome,
) -> RuleResult<i64> {
    let Some(facts) = outcome.rogue_4() else { return Ok(0); };
    // 击破拟态装置只唤醒巧械，奖励在巧械阵亡时发放。
    let machine_kills = outcome
        .enemy_kills
        .get("enemy_2069_skzbox")
        .copied()
        .unwrap_or(0);
    let extra_chests = [
        facts.boxes[0],
        facts.boxes[1],
        machine_kills.min(facts.boxes[2]),
    ];
    let mut gold = facts.boxes[0]
        .saturating_mul(2)
        .saturating_add(facts.boxes[1].saturating_mul(5))
        .saturating_add(machine_kills.saturating_mul(10))
        .saturating_add(
            outcome
                .enemy_kills
                .get("enemy_2070_skzfbx")
                .copied()
                .unwrap_or(0)
                .saturating_mul(5),
        )
        .saturating_sub(facts.machines_escaped.saturating_mul(5))
        // PRTS 国服「古德因纳夫先生」与「萨卡兹的无终奇语」宝箱规则：按无主的财富净额结算。
        .saturating_sub(facts.trader_escaped.saturating_mul(99));
    for (_, buff) in effects(pkg, current, "extra_gold_from_chest") {
        let (id, amount) = configured(&buff)?;
        let index = BOX_IDS.iter().position(|candidate| *candidate == id)
            .or_internal("额外源石锭对应的宝箱编号无效")?;
        gold = gold.saturating_add(amount.saturating_mul(extra_chests[index]));
    }
    for (_, buff) in effects(pkg, current, "battle_event_drop_extra") {
        let (id, amount) = configured(&buff)?;
        if buff.num("drop_event_index") == Some(1.0) && id == GOLD {
            gold = gold.saturating_add(amount.saturating_mul(facts.thorns));
        }
    }
    Ok(gold)
}

pub(in crate::rlv2) fn inspiration_used(pkg: &Package, current: &mut Value) {
    for (slot, buff) in effects(pkg, current, "layer_inspiration") {
        bump_layer(current, &slot, &buff, 1);
    }
}

fn consume_inspiration(current: &mut Value) -> bool {
    let fragments = some_or!(current["module"]["fragment"]["fragments"].as_object_mut(), return false);
    let Some((_, selected)) = fragments
        .iter_mut()
        .filter(|(_, fragment)| {
            fragment["used"].as_bool() != Some(true)
                && fragment["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("rogue_4_fragment_F_"))
        })
        .min_by_key(|(slot, fragment)| {
            (
                fragment["value"].i64_or_zero(),
                std::cmp::Reverse(fragment["weight"].i64_or_zero()),
                slot.to_string(),
            )
        })
    else {
        return false;
    };
    selected["used"] = json!(true);
    super::super::rogue_4_mechanics::update_weight(current);
    true
}

pub(in crate::rlv2) fn battle_finished(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    stage: &str,
    node_type: i64,
    victory: bool,
    perfect: bool,
    outcome: &super::super::battle::BattleOutcome,
    old_level: i64,
    new_level: i64,
    now: i64,
) -> RuleResult {
    if outcome.give_up || outcome.interrupt {
        return Ok(());
    }
    if outcome.rogue_4().is_some_and(|f| f.trader_died) {
        if let Some(slot) = newest_slot(current, super::wish::BELL) {
            current["inventory"]["relic"].as_object_mut().expect("relic slot").remove(&slot);
            state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        }
    }
    let mut rng = SeededRng::new(seed(now, THEME, stage));
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type);
    for (slot, buff) in effects(pkg, current, "layer_after_battle_data") {
        if rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0)) {
            bump_layer(
                current,
                &slot,
                &buff,
                buff.num("scale").unwrap_or(1.0) as i64,
            );
        }
    }
    if victory {
        for (slot, buff) in effects(pkg, current, "layer_after_battle_node") {
            if node.is_some_and(|name| buff.label_value("node") == Some(name)) {
                bump_layer(current, &slot, &buff, 1);
            }
        }
    }
    for (slot, buff) in effects(pkg, current, "layer_battle_cost_inspiration") {
        let before = current["inventory"]["relic"][&slot]["layer"]
            .as_i64()
            .unwrap_or_else(|| count(&buff, "init"));
        if before < count(&buff, "max") && consume_inspiration(current) {
            bump_layer(current, &slot, &buff, 1);
        }
    }
    if !victory {
        return Ok(());
    }
    let box_gold = chest_gold(pkg, current, outcome)?;
    if box_gold < 0 {
        let held = player["property"]["gold"].i64_or_zero();
        add_property_i64(player, "gold", box_gold.max(held.saturating_neg()));
    }
    if perfect {
        for (slot, buff) in effects(pkg, current, "layer_after_perfect_battle") {
            bump_layer(current, &slot, &buff, 1);
        }
    }
    let level = effects(pkg, current, "player_level_rewards")
        .into_iter()
        .map(|(_, buff)| buff)
        .filter(|buff| {
            let level = count(buff, "level");
            old_level < level && new_level >= level
        });
    let extra = effects(pkg, current, "battle_extra_reward")
        .into_iter()
        .map(|(_, buff)| buff);
    let perfect_gain = if perfect {
        effects(pkg, current, "gain_on_perfect")
    } else {
        Vec::new()
    };
    let buffs = extra
        .chain(level)
        .chain(perfect_gain.into_iter().map(|(_, buff)| buff));
    grant_effects(state, pkg, detail, current, player, buffs, now, &mut rng)
}

fn append_drop(rewards: &mut Vec<Value>, id: &str, count: i64) {
    if count > 0 {
        rewards.push(
            json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":count,"sub":0,"exDrop":1}]}),
        );
    }
}

fn extra_drop_rate(buff: &RelicBuff, perfect: bool, used: Option<&str>) -> RuleResult<Option<f64>> {
    let mut eligible = true;
    let mut rate = 1.0;
    for (key, number, label) in &buff.entries {
        match key.as_str() {
            "id" | "count" => {}
            "perfect" => eligible &= number.or_internal("完美作战条件无效")? == 0.0 || perfect,
            "inspiration" => eligible &= number.or_internal("灵感条件无效")? == 0.0 || used.is_some(),
            "certain_inspiration" => {
                let required = label.as_deref().or_internal("指定灵感编号无效")?;
                eligible &= used == Some(required);
            }
            "rate" => {
                rate = number.filter(|p| (0.0..=1.0).contains(p))
                    .or_internal("额外掉落概率无效")?;
            }
            _ => return Err(RuleError::internal(format!("未知的额外掉落条件 {key}"))),
        }
    }
    Ok(eligible.then_some(rate))
}

pub(in crate::rlv2) fn battle_drops(
    pkg: &Package,
    current: &Value,
    battle_id: &str,
    node_type: i64,
    outcome: &super::super::battle::BattleOutcome,
    perfect: bool,
    mut rewards: Vec<Value>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("relic-battle-drop|{battle_id}")));
    let bonuses = resource_bonuses(pkg, current, GOLD);
    let inspiration = outcome.played_out().then(|| inspiration_reward_percent(pkg, current, node_type, GOLD)).flatten();
    let multiplier = bonuses.into_iter().chain(inspiration).fold(1.0, |total, percent| {
        total * (1.0 + percent as f64 / 100.0)
    });
    for item in rewards
        .iter_mut()
        .flat_map(|group| group["items"].as_array_mut().into_iter().flatten())
    {
        if item["id"].as_str() == Some(GOLD) && item["exDrop"].i64_or_zero() == 0 {
            item["count"] =
                json!((item["count"].i64_or_zero() as f64 * multiplier).floor() as i64);
        }
    }
    append_drop(&mut rewards, GOLD, chest_gold(pkg, current, outcome)?);
    let weeping = outcome
        .enemy_kills
        .get("enemy_2073_skzrck")
        .copied()
        .unwrap_or(0);
    append_drop(
        &mut rewards,
        super::super::rogue_4_mechanics::IDEA,
        outcome.rogue_4().map_or(0, |f| f.thorns)
            .saturating_add(weeping.saturating_mul(3)),
    );
    let used = current["module"]["fragment"]["currInspiration"].field_str("id")
        .filter(|id| outcome.played_out() && applicable_inspiration(pkg, id, node_type).is_some());
    for (_, buff) in effects(pkg, current, "battle_extra_drop") {
        let (id, count) = configured(&buff)?;
        let Some(rate) = extra_drop_rate(&buff, perfect, used)? else { continue };
        if !rng_chance(&mut rng, rate) {
            continue;
        }
        if id == "pool_fragment_3" {
            for _ in 0..count {
                let id = super::super::rogue_4_mechanics::random_fragment(
                    pkg, Some(super::super::rogue_4_mechanics::INSPIRATION), &mut rng,
                ).or_internal("额外掉落的灵感池为空")?;
                append_drop(&mut rewards, &id, 1);
            }
        } else {
            append_drop(&mut rewards, id, count);
        }
    }
    for items in rewards.iter_mut().filter_map(|group| group["items"].as_array_mut()) {
        let Some(id) = items.iter().filter_map(|item| item["id"].as_str())
            .find(|id| id.starts_with("rogue_4_relic_")) else { continue };
        let count = extra_relic_options(pkg, current);
        if count > 0 {
            let tier = pkg.rogue_detail(THEME)
                .and_then(|detail| detail.dict_record("Items", id))
                .or_internal("额外藏品选项的物品配置缺失")?
                .require_enum_value("Rarity")?;
            let extras = super::super::rogue_4_mechanics::reward_candidates(
                pkg, current, tier, count + items.len(), &mut rng,
            )?;
            let target = items.len() + count;
            for mut item in extras {
                if items.iter().any(|offered| offered["id"] == item["id"]) {
                    continue;
                }
                item["sub"] = json!(items.len());
                items.push(item);
                if items.len() == target {
                    break;
                }
            }
        }
        break;
    }
    Ok(rewards)
}

pub(in crate::rlv2) fn extra_relic_options(pkg: &Package, current: &Value) -> usize {
    effects(pkg, current, "battle_extra_relic")
        .into_iter()
        .map(|(_, buff)| count(&buff, "count").max(0) as usize)
        .sum()
}

pub(in crate::rlv2) fn shop_multiplier(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    item: &str,
) -> f64 {
    let Some(rarity) = detail.dict_record("Items", item)
        .and_then(|row| row.enum_name("Rarity", "enum__Torappu_RoguelikeGameItemRarity"))
    else {
        return 1.0;
    };
    effects(pkg, current, "shop_discount_rarity")
        .into_iter()
        .map(|(_, buff)| buff)
        .filter(|buff| {
            buff.text("id").as_deref() == Some(GOLD)
                && buff.text("rarity").as_deref() == Some(rarity)
        })
        .filter_map(|buff| {
            buff.num("up")
                .filter(|value| value.is_finite() && *value >= -1.0)
        })
        .fold(1.0, |multiplier, value| multiplier * (1.0 + value))
}

pub(in crate::rlv2) fn trade_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    purchase: bool,
    now: i64,
) -> RuleResult {
    let trigger = if purchase {
        "gift_on_buy"
    } else {
        "gift_on_sacrifice"
    };
    let buffs = effects(pkg, current, trigger)
        .into_iter()
        .map(|(_, buff)| buff);
    let mut rng = SeededRng::new(seed(now, THEME, trigger));
    grant_effects(state, pkg, detail, current, player, buffs, now, &mut rng)
}
