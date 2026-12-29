use super::*;

const MOVING_GOURD: &str = "enemy_2106_dyremy";

pub(crate) const SCULPTURE: &str = "trap_222_rgdysm";

pub(super) const CHESS_PIECE: &str = "trap_226_dychss";

pub(crate) fn record_battle_loot(
    facts: &mut crate::rogue_5_mechanics::Rogue5BattleFacts,
    traps: [Option<&str>; 3],
    actor: &str,
    event: &str,
    count: i64,
) -> bool {
    if let Some(index) = traps.iter().position(|id| *id == Some(actor) && actor == event) {
        facts.gourd_kills[index] = facts.gourd_kills[index].max(count);
        return true;
    }
    let target = match (actor, event) {
        (MOVING_GOURD, trap) if Some(trap) == traps[2] => &mut facts.moving_gourd_kills,
        (MOVING_GOURD, "rogue_thief_reach_exit") => &mut facts.gourd_escapes,
        (SCULPTURE, "rgdysm_get_coin") => &mut facts.sculpture_loot,
        (SCULPTURE, "rgdysm_still_alive") => &mut facts.sculptures_alive,
        _ => return false,
    };
    *target = (*target).max(count);
    true
}

pub(crate) fn settle_battle_loot(
    p: &mut crate::battle::rewards::RewardPhase<'_, '_, '_>,
    earn: &mut Value,
) {
    let outcome = p.battle.outcome;
    let Some(facts) = outcome.rogue_5() else { return; };
    let player = &mut *p.player;
    let relics = held_buffs(p.pkg, &p.current);
    let active = crate::rogue_5_copper::active_buffs(p.pkg, &p.current);
    let mut gourd_counts = facts.gourd_kills;
    gourd_counts[2] = gourd_counts[2].max(facts.moving_gourd_kills).max(
        outcome
            .enemy_kills
            .get(MOVING_GOURD)
            .copied()
            .unwrap_or(0)
            .clamp(0, 1_000),
    );
    let mut gold = gourd_counts
        .iter()
        .zip([2, 5, 10])
        .map(|(count, gold)| count * gold)
        .sum::<i64>();
    let traps = crate::battle::chest_traps(p.detail);
    for buff in relics
        .iter()
        .chain(&active)
        .filter(|buff| buff.key == "extra_gold_from_chest")
    {
        if let Some(index) = buff
            .text("id")
            .and_then(|id| traps.iter().position(|trap| *trap == Some(id.as_str())))
        {
            gold += gourd_counts[index] * buff.num("count").unwrap_or(0.0) as i64;
        }
    }
    gold -= facts.gourd_escapes * 10;
    if gold < 0 {
        let loss = player["property"]["gold"].i64_or_zero()
            .max(0)
            .min(-gold);
        add_property_i64(player, "gold", -loss);
        run_counter_add(p.state, &["goldSpent"], loss);
    }
    let cost = relics
        .iter()
        .filter(|buff| {
            buff.key == "battle_event_cost"
                && buff.text("id").as_deref() == Some("rogue_5_hp")
                && buff.text("event_key").as_deref() == Some("SIMPLE")
                && buff.text("event_args").as_deref() == Some("trap_222_rgdysm,rgdysm_still_alive")
        })
        .map(|buff| buff.num("count").unwrap_or(0.0) as i64)
        .sum::<i64>();
    let loss = inventory::spend_hp_keep_one(p.state, THEME, player, facts.sculptures_alive.saturating_mul(cost));
    if loss > 0 {
        earn["hp"] = json!(earn["hp"].i64_or_zero().saturating_sub(loss));
        earn["damage"] = json!(earn["damage"].i64_or_zero().saturating_add(loss));
        p.pushes.push(crate::push::empty("rlv2BattleEventSimpleEvilTemple"));
    }
    for (index, count) in [(1, gold), (5, facts.sculpture_loot * 4)] {
        if count > 0 {
            p.groups.push(json!({"index": index, "done": 0, "items": [{"id": GOLD, "count": count, "sub": 0}]}));
        }
    }
}
