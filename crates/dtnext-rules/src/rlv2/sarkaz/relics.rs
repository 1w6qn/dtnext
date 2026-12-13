//! 萨卡兹藏品的服务端触发。战斗属性本身由客户端按藏品和 layer 投影。
use super::super::*;

const THEME: &str = super::super::sarkaz_mechanics::THEME;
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
    let mut slots: Vec<_> = current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, relic)| relic["used"].as_bool() != Some(true))
        .filter_map(|(slot, relic)| Some((slot, relic["id"].as_str()?)))
        .collect();
    slots.sort_by(|a, b| a.0.cmp(b.0));
    slots
        .into_iter()
        .flat_map(|(slot, id)| {
            relic_buffs(pkg, THEME, id)
                .into_iter()
                .flatten()
                .filter(move |buff| buff.key == key)
                .map(move |buff| (slot.clone(), buff))
        })
        .collect()
}

fn count(buff: &RelicBuff, key: &str) -> i64 {
    buff.num(key).unwrap_or(0.0) as i64
}

fn configured(buff: &RelicBuff) -> Option<(String, i64)> {
    let id = buff.text("id")?;
    let amount = count(buff, "count");
    (amount != 0 && !id.is_empty()).then_some((id, amount))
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
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let Some(slot) = newest_slot(current, id) else {
        return Ok(Vec::new());
    };
    let buffs = relic_buffs(pkg, THEME, id).unwrap_or_default();
    if current["game"]["mode"].as_str() == Some("NORMAL") {
        run_counter_add(state, &["sarkaz", "relics", id], 1);
    }
    if let Some(init) = buffs
        .iter()
        .filter(|buff| buff.key.starts_with("layer_"))
        .find_map(|buff| buff.num("init"))
    {
        current["inventory"]["relic"][&slot]["layer"] = json!(init as i64);
    }
    super::super::training_effects::apply_band(state, pkg, THEME, id, &mut current["troop"])?;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("relic-gain|{slot}|{id}")));
    let mut pushes = Vec::new();
    for buff in buffs {
        if buff.key == "count_a_to_b" && buff.text("id_b").as_deref() == Some("rogue_4_shield") {
            let (key, leave) = match buff.text("id_a").as_deref() {
                Some("rogue_4_hp") => ("current", 1),
                Some("rogue_4_hpmax") => ("max", 0),
                _ => continue,
            };
            let value = player["property"]["hp"][key].as_i64().unwrap_or(0);
            let transfer = value.saturating_sub(leave).max(0);
            add_property_i64(player, "shield", transfer);
            player["property"]["hp"][key] = json!(value.saturating_sub(transfer).max(1));
            continue;
        }
        let Some((item, amount)) = configured(&buff) else {
            continue;
        };
        match buff.key.as_str() {
            "immediate_reward" => {
                pushes.extend(grant_configured(
                    state, pkg, detail, current, player, &item, amount, now, &mut rng,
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
    sarkaz_mechanics::refresh_fragment_weights(pkg, current);
    sarkaz_mechanics::update_troop_weights(pkg, current);
    project_layers(pkg, detail, current, player);
    super::super::sarkaz_refresh::refresh_projection(state, pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn project_layers(
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &Value,
) {
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0);
    let hidden = current["map"]["zones"][zone.to_string()]["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("zone_portal_"));
    let mut held_by_type = std::collections::BTreeMap::new();
    if let Some(relics) = current["inventory"]["relic"].as_object() {
        for item in relics.values().filter(|item| item["used"] != true) {
            if let Some(kind) = item["id"]
                .as_str()
                .and_then(|id| scrap::row(detail, "Items", id))
                .and_then(|row| row.i64("SubType"))
                .and_then(|index| pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType", index))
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
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    count: i64,
    now: i64,
    rng: &mut SeededRng,
) -> Result<Vec<Value>, RuleError> {
    let items = match id {
        "pool_sacrifice_n" | "pool_sacrifice_r" => {
            let rarity = if id.ends_with("_r") { 3 } else { 2 };
            super::super::sarkaz_mechanics::reward_candidates(pkg, current, rarity, count.max(0) as usize, rng)?
        }
        "pool_fragment_3" | "pool_fragment_4" | "pool_fragment_5" => {
            let kind = match id {
                "pool_fragment_3" => super::super::sarkaz_mechanics::INSPIRATION,
                "pool_fragment_4" => super::super::sarkaz_mechanics::WISH,
                _ => super::super::sarkaz_mechanics::IDEA_TYPE,
            };
            (0..count.max(0))
                .filter_map(|_| super::super::sarkaz_mechanics::random_fragment(pkg, Some(kind), rng))
                .map(|id| json!({"id":id,"count":1}))
                .collect()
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
            let mut candidates = sarkaz_mechanics::relic_candidates(pkg, current, 2..=3)?;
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
        pushes.extend(grant_reward_item(
            state, pkg, THEME, detail, player, current, &item, now,
        )?);
    }
    Ok(pushes)
}

fn grant_effects(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    buffs: impl Iterator<Item = RelicBuff>,
    now: i64,
    rng: &mut SeededRng,
) -> Result<(), RuleError> {
    for (id, count) in buffs.filter_map(|buff| configured(&buff)) {
        grant_configured(state, pkg, detail, current, player, &id, count, now, rng)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn node_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    node_type: i64,
    now: i64,
    event: i64,
) -> Result<(), RuleError> {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("node|{event}")));
    let node = pkg
        .enum_name("enum__Torappu_RoguelikeEventType", node_type)
        .unwrap_or_default();
    let node_matches = |buff: &RelicBuff| {
        buff.text("node").is_some_and(|types| {
            types.split(',').any(|kind| {
                kind == node || (kind == "NOBAT" && node_type != 0 && node_type & BATTLE_MASK == 0)
            })
        })
    };
    let actual_weight = super::super::sarkaz_mechanics::total_weight(current);
    let conditional = effects(pkg, current, "condition_node_into_reward")
        .into_iter()
        .filter(|(_, buff)| {
            buff.num("condition_fragments_total_weight") == Some(1.0)
                // LOWER 以黑板 threshold 为下限。游戏文案为负荷大于 20。
                && buff.text("condition").as_deref() == Some("LOWER")
                && actual_weight >= count(buff, "condition_count")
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
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    floor: i64,
    now: i64,
) -> Result<(), RuleError> {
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
        let (id, amount) = configured(&buff)
            .filter(|(_, amount)| *amount > 0)
            .ok_or_else(|| RuleError::internal("驮兽离队奖励配置缺失"))?;
        for _ in 0..amount {
            let inst = super::mechanics::add_fragment(state, pkg, current, &id, now)?;
            fragments.push(json!({"id":id,"count":1,"instId":inst}));
        }
        current["inventory"]["relic"][slot]["used"] = json!(true);
    }
    player["traderReturn"] = json!({"FRAGMENT":fragments});
    state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    Ok(())
}

pub(in crate::rlv2) fn hidden_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> Result<(), RuleError> {
    project_layers(pkg, detail, current, player);
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0);
    let mut rng = SeededRng::new(seed(now, THEME, &format!("hidden|{zone}")));
    let buffs = effects(pkg, current, "secret_into_reward")
        .into_iter()
        .map(|(_, buff)| buff);
    grant_effects(state, pkg, detail, current, player, buffs, now, &mut rng)
}

fn resource_bonuses(pkg: &Package, current: &Value, id: &str) -> Vec<i64> {
    let zone = current["player"]["cursor"]["zone"]
        .as_i64()
        .unwrap_or_default();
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
    let levels = pkg.record_list("enemy_database", "Enemies", enemy)?;
    let loss = levels.table(0)?.table("EnemyData")?.table("LifePointReduce")?;
    (loss.bool("MDefined") == Some(true)).then(|| loss.i64("MValue").unwrap_or(0).max(0))
}

pub(in crate::rlv2) fn battle_facts(pkg: &Package, report: &Value) -> BattleFacts {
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
    for row in stats["enemyStats"].as_array().into_iter().flatten() {
        let key = &row["Key"];
        if key["counterType"].as_i64() != Some(2) && key["counterType"] != "REACH_EXIT" {
            continue;
        }
        let count = row["Value"].as_i64().unwrap_or(0).max(0);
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
    facts
}

pub(in crate::rlv2) fn box_count(boxes: &Value) -> i64 {
    boxes
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(Value::as_i64)
        .sum()
}

pub(in crate::rlv2) fn battle_boxes(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    stage: &str,
    battle_seed: u64,
) -> Value {
    if super::super::sarkaz_challenge::id(current) == Some(12) {
        return super::super::sarkaz_challenge::battle_boxes(current, pkg, stage, battle_seed);
    }
    let mut boxes = Map::new();
    let Some(slots) = scrap::row(detail, "Stages", stage).and_then(|row| row.list("BoxProb"))
    else {
        return Value::Object(boxes);
    };
    let mut rng = SeededRng::new(battle_seed);
    let boost = if super::super::sarkaz_era::prosperity(current) {
        2.0
    } else {
        1.0
    };
    for index in 0..slots.len() {
        let chance = f64::from(slots.f32(index).unwrap_or_default()) * boost;
        if rng_chance(&mut rng, chance.min(1.0)) {
            let id = match rng_below(&mut rng, 13) {
                0..=8 => BOX_IDS[0],
                9..=11 => BOX_IDS[1],
                _ => BOX_IDS[2],
            };
            let count = boxes.get(id).and_then(Value::as_i64).unwrap_or(0);
            boxes.insert(id.into(), json!(count + 1));
        }
    }
    Value::Object(boxes)
}

fn chest_gold(pkg: &Package, current: &Value, outcome: &super::super::battle::BattleOutcome) -> i64 {
    let facts = &outcome.sarkaz;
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
        if let Some((id, amount)) = configured(&buff) {
            if let Some(index) = BOX_IDS.iter().position(|candidate| *candidate == id) {
                gold = gold.saturating_add(amount.saturating_mul(extra_chests[index]));
            }
        }
    }
    for (_, buff) in effects(pkg, current, "battle_event_drop_extra") {
        if count(&buff, "drop_event_index") == 1 && buff.text("id").as_deref() == Some(GOLD) {
            gold = gold.saturating_add(count(&buff, "count").saturating_mul(facts.thorns));
        }
    }
    gold
}

pub(in crate::rlv2) fn inspiration_used(pkg: &Package, current: &mut Value) {
    for (slot, buff) in effects(pkg, current, "layer_inspiration") {
        bump_layer(current, &slot, &buff, 1);
    }
}

fn consume_inspiration(current: &mut Value) -> bool {
    let Some(fragments) = current["module"]["fragment"]["fragments"].as_object_mut() else {
        return false;
    };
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
                fragment["value"].as_i64().unwrap_or_default(),
                std::cmp::Reverse(fragment["weight"].as_i64().unwrap_or_default()),
                slot.to_string(),
            )
        })
    else {
        return false;
    };
    selected["used"] = json!(true);
    super::super::sarkaz_mechanics::update_weight(current);
    true
}

pub(in crate::rlv2) fn battle_finished(
    state: &mut PlayerState,
    pkg: &Package,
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
) -> Result<(), RuleError> {
    if outcome.give_up || outcome.interrupt {
        return Ok(());
    }
    if outcome.sarkaz.trader_died {
        if let Some(slot) = newest_slot(current, super::wish::BELL) {
            current["inventory"]["relic"].as_object_mut().expect("relic slot").remove(&slot);
            state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        }
    }
    let mut rng = SeededRng::new(seed(now, THEME, stage));
    let node = pkg
        .enum_name("enum__Torappu_RoguelikeEventType", node_type)
        .unwrap_or_default();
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
            if buff.text("node").as_deref() == Some(node) {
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
    let box_gold = chest_gold(pkg, current, outcome);
    if box_gold < 0 {
        let held = player["property"]["gold"].as_i64().unwrap_or(0);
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

pub(in crate::rlv2) fn battle_drops(
    pkg: &Package,
    current: &Value,
    battle_id: &str,
    outcome: &super::super::battle::BattleOutcome,
    perfect: bool,
    mut rewards: Vec<Value>,
    now: i64,
) -> Vec<Value> {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("relic-battle-drop|{battle_id}")));
    let bonuses = resource_bonuses(pkg, current, GOLD);
    let multiplier = bonuses.iter().fold(1.0, |total, percent| {
        total * (1.0 + *percent as f64 / 100.0)
    });
    for item in rewards
        .iter_mut()
        .flat_map(|group| group["items"].as_array_mut().into_iter().flatten())
    {
        if item["id"].as_str() == Some(GOLD) && item["exDrop"].as_i64().unwrap_or(0) == 0 {
            item["count"] =
                json!((item["count"].as_i64().unwrap_or(0) as f64 * multiplier).floor() as i64);
        }
    }
    append_drop(&mut rewards, GOLD, chest_gold(pkg, current, outcome));
    let weeping = outcome
        .enemy_kills
        .get("enemy_2073_skzrck")
        .copied()
        .unwrap_or(0);
    append_drop(
        &mut rewards,
        super::super::sarkaz_mechanics::IDEA,
        outcome
            .sarkaz
            .thorns
            .saturating_add(weeping.saturating_mul(3)),
    );
    let inspiring = !current["module"]["fragment"]["currInspiration"].is_null();
    for (_, buff) in effects(pkg, current, "battle_extra_drop") {
        if (count(&buff, "perfect") > 0 && !perfect)
            || (count(&buff, "inspiration") > 0 && !inspiring)
            || !rng_chance(&mut rng, buff.num("rate").unwrap_or(1.0))
        {
            continue;
        }
        let Some((id, count)) = configured(&buff) else {
            continue;
        };
        if id == "pool_fragment_3" {
            for _ in 0..count.max(0) {
                if let Some(id) =
                    super::super::sarkaz_mechanics::random_fragment(pkg, Some(super::super::sarkaz_mechanics::INSPIRATION), &mut rng)
                {
                    append_drop(&mut rewards, &id, 1);
                }
            }
        } else {
            append_drop(&mut rewards, &id, count);
        }
    }
    if let Some(items) = rewards
        .iter_mut()
        .filter_map(|group| group["items"].as_array_mut())
        .find(|items| {
            items.iter().any(|item| {
                item["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("rogue_4_relic_"))
            })
        })
    {
        let count = extra_relic_options(pkg, current);
        if count > 0 {
            let tier = items
                .first()
                .and_then(|item| item["id"].as_str())
                .and_then(|id| {
                    pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
                        .and_then(|detail| scrap::row(&detail, "Items", id))
                        .and_then(|row| row.i64("Rarity"))
                })
                .unwrap_or(3);
            if let Ok(extras) =
                super::super::sarkaz_mechanics::reward_candidates(pkg, current, tier, count + items.len(), &mut rng)
            {
                let mut added = 0;
                for mut item in extras {
                    if items.iter().any(|offered| offered["id"] == item["id"]) {
                        continue;
                    }
                    item["sub"] = json!(items.len());
                    items.push(item);
                    added += 1;
                    if added == count {
                        break;
                    }
                }
            }
        }
    }
    rewards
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
    let Some(rarity) = scrap::row(detail, "Items", item)
        .and_then(|row| row.i64("Rarity"))
        .and_then(|value| pkg.enum_name("enum__Torappu_RoguelikeGameItemRarity", value))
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
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    purchase: bool,
    now: i64,
) -> Result<(), RuleError> {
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
