use super::*;

pub(crate) fn level_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    previous_level: i64,
    now: i64,
) -> RuleResult {
    let level = player["property"]["level"].as_i64().unwrap_or(previous_level);
    if level <= previous_level {
        return Ok(());
    }
    for buff in held_buffs(pkg, current).into_iter().filter(|buff| buff.key == "player_level_rewards") {
        let threshold = buff.num("level").unwrap_or(0.) as i64;
        if previous_level < threshold && threshold <= level {
            let Some(id) = buff.text("id") else { continue };
            let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
            let count = buff.num("count").unwrap_or(1.) as i64;
            RunRewards::new(pkg, THEME, &detail, now)
                .from_level_up()
                .give(state, player, current, &id, count)?;
        }
    }
    Ok(())
}

fn battle_bonus(buffs: &[RelicBuff], item: &str) -> Vec<i64> {
    crate::buffs::reward_percentages(buffs, item, |mask| {
        mask.is_none_or(|tags| tags.split(',').any(|tag| tag == "battle"))
    })
}

pub(crate) fn apply_bonus(base: i64, bonuses: &[i64]) -> i64 {
    let amount = bonuses.iter().fold(base as f64, |amount, bonus| {
        amount * (100 + bonus).max(0) as f64 / 100.0
    });
    (amount + 1e-9).floor() as i64
}

pub(crate) fn base_rewards(stage: &str, zone: i64, node_type: i64) -> Option<(i64, i64)> {
    if let Some(id) = stage.strip_prefix("ro5_sv_") {
        return Some(match id.split('_').next() {
            Some("10") => (20, 10),
            Some("11" | "12") => (20, 8),
            _ => (15, 8),
        });
    }
    let elite = node_type & 2 != 0 || stage.starts_with("ro5_e_t_");
    if let Some(id) = stage
        .strip_prefix("ro5_e_t_")
        .or_else(|| stage.strip_prefix("ro5_t_"))
    {
        return Some(match (id, elite) {
            ("1", false) => (10, 2),
            ("2", false) => (12, 2),
            ("2", true) => (38, 6),
            ("10", true) => (25, 2),
            ("3", false) => (13, 3),
            ("4" | "5", false) => (25, 3),
            ("8", true) => (25, 2),
            (_, true) => (36, 5),
            _ => (20, 5),
        });
    }
    match stage {
        "ro5_duel_1" | "ro5_duel_1_b" | "ro5_duel_3" => return Some((13, 3)),
        "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4" => return Some((16, 3)),
        "ro5_dv_5" => return Some((22, 3)),
        "ro5_ev_1" => return Some((10, 2)),
        "ro5_ev_2" => return Some((15, 5)),
        crate::rogue_5_mechanics::RECALL_STAGE => return Some((70, 8)),
        "ro5_b_1" | "ro5_b_2" | "ro5_b_3" => return Some((32, 5)),
        "ro5_b_1_b" | "ro5_b_2_b" | "ro5_b_3_b" => return Some((36, 5)),
        _ => {}
    }
    if crate::rogue_5_mechanics::trial(stage) {
        return Some((13, 3));
    }
    if stage.starts_with("ro5_b_") {
        return match zone {
            5 => Some((50, 8)),
            6 | 7 => Some((70, 8)),
            _ => None,
        };
    }
    Some(match (zone, elite) {
        (1, false) => (10, 1),
        (1, true) => (12, 2),
        (2, false) => (12, 2),
        (2, true) => (18, 2),
        (3, false) => (13, 2),
        (3, true) => (25, 3),
        (4, false) => (15, 2),
        (4, true) => (30, 3),
        (5, false) => (20, 2),
        (5..=7, true) => (36, 5),
        (6..=7, false) => (20, 5),
        _ => return None,
    })
}

pub(crate) fn exp_bonus(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    stage: &str,
    node_type: i64,
) -> Vec<i64> {
    let active = crate::rogue_5_copper::active_buffs(pkg, current);
    if active.iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("BATTLE_NO_EXP")
    }) {
        return vec![-100];
    }
    use crate::buffs::{EffectQuery, Phase, Stack, View};
    let unlocked = crate::development::run_nodes(state, THEME);
    let growth = View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle);
    let mut bonus = growth.percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", EXP)).collect::<Vec<_>>();
    let relics = held_buffs(pkg, current);
    bonus.extend(battle_bonus(&relics, EXP));
    let drawn = crate::rogue_5_copper::lucky_counts(pkg, current, None, true);
    for buff in relics {
        if let Some(lucky) = buff
            .text("lucky_level")
            .filter(|_| buff.key == "battle_extra_exp_copper_draw")
        {
            let count = drawn.get(lucky.as_str()).copied().unwrap_or(0);
            bonus.push((buff.num("ratio").unwrap_or(0.0) * 100.0 * count as f64).round() as i64);
        }
    }
    let sky = stage.starts_with("ro5_sv_");
    let (field, kind) = if sky {
        (
            "node_sky",
            if node_type & 2 != 0 {
                "BATTLE_HARD"
            } else {
                "BATTLE"
            },
        )
    } else {
        (
            "node",
            if stage.starts_with("ro5_b_") {
                "BATTLE_BOSS"
            } else if node_type & 2 != 0 {
                "BATTLE_ELITE"
            } else if node_type & 1 != 0 {
                "BATTLE_NORMAL"
            } else {
                ""
            },
        )
    };
    for buff in active {
        if buff.key == "node_extra_exp"
            && buff
                .text(field)
                .is_some_and(|nodes| nodes.split(',').any(|node| node == kind))
        {
            bonus.push((buff.num("ratio").unwrap_or(0.0) * 100.0).round() as i64);
        }
    }
    bonus
}

pub(crate) fn append_gold(pkg: &Package, current: &Value, amount: i64, rewards: &mut Vec<Value>) {
    let count = apply_bonus(amount, &battle_bonus(&held_buffs(pkg, current), GOLD));
    if count > 0 {
        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": GOLD, "count": count, "sub": 0}]}));
    }
}

pub(crate) fn tag_rewards(
    rewards: &mut Vec<Value>,
    loot: &mut Vec<Value>,
    copper_gift: Option<usize>,
) {
    let mut open = (0..).filter(|index| !matches!(index, 1 | 4 | 5));
    for (position, group) in rewards.iter_mut().enumerate() {
        group["index"] = if copper_gift == Some(position) {
            json!(4)
        } else {
            json!(open.next().unwrap_or_default())
        };
    }
    rewards.append(loot);
    rewards.sort_by_key(|reward| reward["index"].as_i64());
}

pub(in super::super) fn battle_coin_options(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    roll: u64,
    normal_only: bool,
) -> Vec<Value> {
    let extra = native_growth::run(state, pkg, THEME, Growth::CoinOptions);
    super::super::copper::battle_coins(pkg, detail, current, roll, normal_only, 1 + extra as usize)
        .into_iter()
        .enumerate()
        .map(|(sub, id)| json!({"id": id, "count": 1, "sub": sub}))
        .collect()
}

pub(crate) fn duel_rewards(
    p: &mut crate::battle::rewards::RewardPhase<'_, '_, '_>, won: bool,
) -> RuleResult<Vec<Value>> {
    let state = &mut *p.state;
    let pkg = p.pkg;
    let detail = p.detail;
    let current = &p.current;
    let snapshot = p.battle.snapshot;
    let group = p.battle.outcome.duel.group;
    let stage = snapshot["stage"].str_or_empty();
    let battle_id = snapshot["battleId"].str_or_empty();
    let doubles = matches!(stage, "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4");
    let roll = |state: &mut PlayerState, source: &str| {
        random::keyed(state, current, "battle", &format!("duel|{battle_id}|{source}"))
    };
    let tickets = recruit::profession_tickets(detail, THEME);
    let mut rewards = Vec::new();
    let mut reward = |items: Vec<Value>| {
        if !items.is_empty() {
            rewards.push(json!({"index": rewards.len(), "done": 0, "items": items}));
        }
    };
    let (coins, extra_tickets) = match (won, group, doubles) {
        (true, 1, _) => (2, 0),
        (true, 2, _) => (1, 0),
        (true, 3, _) => (0, 1 + rng_below(&mut SeededRng::new(roll(state, "count")), 2)),
        (false, 1, _) => (1, 0),
        (false, 2, _) | (false, 3, false) => (2, 0),
        (false, 3, true) => (1, 1),
        _ => (0, 0),
    };
    for slot in 0..coins {
        let seed = roll(state, &format!("coin|{slot}"));
        reward(battle_coin_options(state, pkg, detail, current, seed, false));
    }
    for id in pick_n(roll(state, "extra-ticket"), &tickets, extra_tickets) {
        let id = crate::battle_reward::recruit_ticket_variant(pkg, current, THEME, &id, "battle");
        reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
    }
    if won && matches!(group, 2 | 3) {
        let relic_seed = roll(state, "relic");
        if let Some(id) = rogue_5_mechanics::pick_relics(state, detail, current, false, relic_seed, 1)?.first() {
            reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
        }
    }
    let choices: Vec<_> = pick_n(roll(state, "tickets"), &tickets, 2)
        .into_iter()
        .enumerate()
        .map(|(sub, id)| json!({"id": id, "count": 1, "sub": sub}))
        .collect();
    if !choices.is_empty() {
        let mut choice_group = vec![json!({"index": 0, "done": 0, "items": choices})];
        crate::battle_reward::append_recruit_ticket_rewards(
            state, pkg, detail, current, p.battle, &mut choice_group,
        )?;
        rewards.extend(choice_group);
    }
    Ok(rewards)
}
