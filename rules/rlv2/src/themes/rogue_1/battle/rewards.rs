use super::resources::award_gold_in_zone;
use super::*;

pub(crate) fn reward(rewards: &mut Vec<Value>, id: &str, count: i64, extra: bool) {
    let mut row = json!({
        "index": rewards.len(), "done": 0,
        "items": [{ "sub": 0, "id": id, "count": count }],
    });
    if extra {
        row["exDrop"] = json!(1);
    }
    rewards.push(row);
}

pub(crate) fn base_rewards(
    stage: &str,
    zone: i64,
    node_type: i64,
    perfect: bool,
) -> Option<(i64, i64)> {
    const NORMAL: [(i64, i64, i64); 6] = [
        (10, 12, 3),
        (12, 14, 3),
        (16, 19, 3),
        (20, 24, 4),
        (25, 30, 4),
        (25, 30, 4),
    ];
    const ELITE: [(i64, i64, i64); 6] = [
        (12, 14, 4),
        (18, 21, 4),
        (24, 28, 5),
        (30, 36, 5),
        (38, 45, 6),
        (45, 54, 6),
    ];
    let floor = usize::try_from(zone.checked_sub(1)?).ok()?;
    let (exp, perfect_exp, gold) = match stage {
        "ro1_t_1" => (3, 3, 1),
        "ro1_t_2" => (6, 7, 2),
        "ro1_t_3" => (7, 8, 3),
        "ro1_t_4" => (9, 10, 5),
        "ro1_ev_1" => (40, 48, 10),
        "ro1_ev_2" | "ro1_ev_4" => (24, 28, 5),
        "ro1_ev_3" | "ro1_ev_5" => (32, 38, 7),
        _ => match node_type {
            1 => *NORMAL.get(floor)?,
            2 => *ELITE.get(floor)?,
            4 if zone == 5 => (50, 60, 7),
            4 => (32, 38, 6),
            32 if stage.starts_with("ro1_e_1_") => ELITE[0],
            _ => return None,
        },
    };
    Some((if perfect { perfect_exp } else { exp }, gold))
}

pub(super) fn apply_percentages(base: f64, bonuses: &[i64]) -> f64 {
    bonuses.iter().fold(base, |value, &bonus| value * (1.0 + bonus as f64 / 100.0))
}

pub(crate) fn battle_rewards(
    p: &mut crate::battle::rewards::RewardPhase<'_, '_, '_>,
) -> RuleResult<Vec<Value>> {
    let state = &mut *p.state;
    let pkg = p.pkg;
    let detail = p.detail;
    let current = &p.current;
    let snapshot = p.battle.snapshot;
    let node_type = p.battle.kind;
    let zone_end = p.battle.zone_end;
    let stage = snapshot["stage"].str_or_empty();
    let battle_id = snapshot["battleId"].str_or_empty();
    let zone = snapshot["zone"].as_i64().unwrap_or(1);
    let zone_key = zone.to_string();
    let elite = node_type == 2;
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("castle-reward|{battle_id}")));
    let mut rewards = Vec::new();
    if let Some((_, base_gold)) = base_rewards(stage, zone, node_type, false) {
        let mut bonuses = relic_modifiers(pkg, current, "up_reward", GOLD);
        if p.result.capsule == 2 {
            bonuses.push(50);
        }
        let gold = apply_percentages(base_gold as f64, &bonuses).round().max(0.0) as i64;
        reward(&mut rewards, GOLD, award_gold_in_zone(detail, current, &zone_key, gold), false);
        if p.result.boxes > 0 {
            let box_value = if p.result.capsule == 15 { 6 } else { 1 };
            reward(
                &mut rewards,
                GOLD,
                award_gold_in_zone(detail, current, &zone_key, p.result.boxes.saturating_mul(box_value)),
                true,
            );
        }
        if !zone_end && !zone_has(current, &zone_key, "variation_2") {
            if let Some((id, scarlet)) = roll_capsule(pkg, detail, current, snapshot, stage, elite, &mut rng) {
                // 领取前用同类占位图标隐藏实际剧目，实际 ID 只保存在服务端。
                let public_id = if scarlet {
                    "rogue_1_capsule_14"
                } else {
                    "rogue_1_capsule_1"
                };
                let index = rewards.len().to_string();
                reward(&mut rewards, public_id, 1, false);
                rewards.last_mut().expect("reward appended")["items"][0]["_actual_id"] =
                    json!("1234");
                crate::ext::ext_set(state, &["rlv2", "run", "dramaRewards", &index], json!(id))?;
            }
        }
        for _ in 0..(i64::from(elite || node_type == 4)
            + i64::from(p.result.capsule == 20 || (p.result.capsule == 16 && p.result.damage.hp > 0)))
        {
            let pool = crate::archive::relics::pool(state, detail, current, THEME);
            if let Some(id) = pool.get(rng_below(&mut rng, pool.len())) {
                let index = rewards.len();
                let mut items = vec![json!({"id":id,"count":1,"sub":0})];
                let mut extras = SeededRng::new(random::keyed(state, current, "battle", &format!("clover|{battle_id}|{index}")));
                crate::battle::extend_collectible_choices(pkg, current, &mut items, pool.iter().map(String::as_str), None, &mut extras);
                rewards.push(json!({"index":index,"done":0,"items":items}));
            }
        }
        if node_type & 7 != 0 {
            crate::battle_reward::append_recruit_ticket_rewards(
                state, pkg, detail, current, p.battle, &mut rewards,
            )?;
        }
    }
    crate::rogue_1_endings::battle_rewards(current, stage, zone, &mut rewards);
    Ok(rewards)
}

fn roll_capsule<'a>(
    pkg: &Package,
    detail: &Record<'a>,
    current: &Value,
    snapshot: &Value,
    stage: &str,
    elite: bool,
    rng: &mut SeededRng,
) -> Option<(&'a str, bool)> {
    let row = stage_row(detail, stage)?;
    let scarlet = elite && crate::difficulty_effects::current(pkg, current).enabled("drama.scarlet");
    let chance = row.f32(if scarlet { "RedCapsuleProb" } else { "CapsuleProb" })?;
    if !rng_chance(rng, f64::from(chance)) {
        return None;
    }
    let zone = snapshot["zone"].as_i64()?.to_string();
    let nodes = current["map"]["zones"][&zone]["nodes"].as_object()?;
    let start = snapshot["node"].as_str()?.to_owned();
    let mut reachable = std::collections::BTreeSet::from([start.clone()]);
    let mut next = vec![start];
    let mut mask = 0;
    while let Some(index) = next.pop() {
        let node = some_or!(nodes.get(&index), continue);
        for edge in node["next"].array_items() {
            let x = edge["x"].as_i64().unwrap_or(-1);
            let y = edge["y"].as_i64().unwrap_or(-1);
            let target = (x * 100 + y).to_string();
            if reachable.insert(target.clone()) {
                mask |= nodes.get(&target).and_then(|node| node.field_i64("type")).unwrap_or(0);
                next.push(target);
            }
        }
    }
    let rows = key_values(detail.list("CapsuleDict"))
        .filter_map(|(id, row)| {
            let index = id.strip_prefix(CAPSULE_PREFIX)?.parse::<i64>().ok()?;
            let effect = row.i64("MaskType")?;
            ((index >= SCARLET_FIRST) == scarlet && effect & mask != 0).then_some(id)
        })
        .collect();
    draw(rng, rows).map(|id| (id, scarlet))
}

pub(crate) fn random_relic(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rng: &mut SeededRng,
    rare: bool,
) -> Option<String> {
    let mut pool = crate::archive::relics::pool(state, detail, current, THEME);
    if rare {
        pool.retain(|id| detail.dict_record("Items", id).and_then(|item| item.i64("Rarity")) == Some(4));
    }
    draw(rng, pool)
}

fn scarlet_rest_tickets(detail: &Record<'_>) -> Vec<String> {
    item_pool(detail, THEME, "ticket").into_iter()
        .filter(|id| id.ends_with("_red") && detail.dict_record("RecruitTickets", id)
            .and_then(|row| row.list("ExtraFreeRarity")).and_then(|row| row.i64(0)) == Some(5))
        .collect()
}

/// Charge and entry are one landing transaction. The existing recruit queue
/// prepends the ticket ahead of, rather than replacing, the safe-room scene.
pub(crate) fn grant_scarlet_rest_ticket(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    kind: i64,
    now: i64,
    event: &str,
) -> RuleResult {
    if kind != EV_REST || drama_id(current) != 18 || current["buff"]["capsule"]["active"] != true {
        return Ok(());
    }
    let mut rng = SeededRng::new(random::keyed(state, current, "castle-rest", event));
    let id = draw(&mut rng, scarlet_rest_tickets(detail))
        .or_internal("原包缺少猩红梦中奇缘的高级招募券")?;
    let mut player = current["player"].clone();
    RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, 1)?;
    current["player"] = player;
    current["buff"]["capsule"] = Value::Null;
    Ok(())
}

pub(crate) fn scene_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    deterministic: &mut Vec<(String, i64)>,
    additional: &mut [Value],
    event: &str,
) {
    let capsule = drama_id(current);
    if current["buff"]["capsule"]["active"].as_bool() != Some(true) {
        return;
    }
    match (node_type, capsule) {
        (16, 5 | 18) => {
            let mut rng = SeededRng::new(random::keyed(state, current, "castle-rest", event));
            let tickets = if capsule == 18 {
                // Existing pending rest scenes may already have paid the HP.
                scarlet_rest_tickets(detail)
            } else {
                item_pool(detail, THEME, "ticket").into_iter()
                    .filter(|id| id.rsplit_once('_').is_some_and(|(_, suffix)| {
                        suffix == "5star" || dtnext_rules_core::character::OperatorProfession::is_ticket(suffix)
                    }))
                    .collect()
            };
            if let Some(id) = draw(&mut rng, tickets) {
                deterministic.push((id, 1));
            }
        }
        (16, 12 | 25) => {
            let multiplier = if capsule == 12 { 2 } else { 3 };
            for (_, count) in deterministic {
                if *count > 0 {
                    *count = count.saturating_mul(multiplier);
                }
            }
            for item in additional {
                if let Some(count) = item["count"].as_i64().filter(|count| *count > 0) {
                    item["count"] = json!(count.saturating_mul(multiplier));
                }
            }
        }
        (128, 13 | 26) => {}
        _ => return,
    }
    current["buff"]["capsule"] = Value::Null;
}
