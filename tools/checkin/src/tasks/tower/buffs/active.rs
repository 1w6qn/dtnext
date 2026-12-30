use super::*;
use std::cmp::Reverse;

fn ranged(profession: &str) -> bool {
    matches!(profession, "SNIPER" | "CASTER" | "SUPPORT" | "MEDIC")
}

fn panel(tower: &Tower, member: &Value, key: &str) -> i64 {
    let id = text(&member["charId"]);
    let phase = number(&member["evolvePhase"]).max(0) as usize;
    let frames = list(&tower.chars[id]["phases"][phase]["attributesKeyFrames"]);
    let level = number(&member["level"]);
    let Some(low) = frames.iter().rev().find(|f| number(&f["level"]) <= level) else {
        return 0;
    };
    let high = frames
        .iter()
        .find(|f| number(&f["level"]) >= level)
        .unwrap_or(low);
    let to = number(&high["level"]);
    let from = number(&low["level"]);
    let base = number(&low["data"][key]);
    if to <= from {
        return base;
    }
    base + (number(&high["data"][key]) - base) * (level - from) / (to - from)
}

pub(super) struct Selection<'a> {
    front: &'a str,
    tank: &'a str,
    high: &'a str,
    copy: &'static str,
    expensive: Vec<&'a str>,
    casters: usize,
}

impl<'a> Selection<'a> {
    pub(super) fn new(tower: &Tower, squad: &'a [Value]) -> Self {
        let mut ranked: Vec<_> = squad
            .iter()
            .map(|op| {
                (
                    Reverse(panel(tower, op, "atk")),
                    Reverse(panel(tower, op, "maxHp")),
                    text(&op["charId"]),
                    role(text(&op["profession"])),
                    panel(tower, op, "cost"),
                )
            })
            .collect();
        ranked.sort_unstable();
        let front = ranked
            .iter()
            .find(|r| !r.3.is_empty() && !ranged(r.3))
            .map_or("", |r| r.2);
        let tank = ranked
            .iter()
            .find(|r| matches!(r.3, "TANK" | "WARRIOR"))
            .map_or("", |r| r.2);
        let (high, copy) = ranked
            .iter()
            .find(|r| ranged(r.3) && r.3 != "MEDIC")
            .map_or(("", ""), |r| (r.2, r.3));
        let casters = ranked.iter().filter(|r| r.3 == "CASTER").count();
        ranked.sort_by_key(|r| Reverse(r.4));
        let expensive = ranked
            .iter()
            .filter(|r| matches!(r.3, "SNIPER" | "CASTER"))
            .take(2)
            .map(|r| r.2)
            .collect();
        Self {
            front,
            tank,
            high,
            copy,
            expensive,
            casters,
        }
    }

    pub(super) fn apply(&self, card: &str, stats: &mut Value, member: &Value, parts: &mut Pieces) {
        let id = text(&member["charId"]);
        let profession = role(text(&member["profession"]));
        match card {
            "card_01" if member["groupId"] == "abyssal" => parts.push(profession),
            "card_05" if id == self.front => multiply(stats, "atkScale", 1.4),
            "card_tower_05" if id == self.tank => add(stats, "blockAdd", 2.),
            "card_tower_06" => {
                add(stats, "spRecoveryAdd", 0.2);
                add(stats, "attackSpeedAdd", 10.);
            }
            "card_tower_07" if id == self.front => {
                let roles: BTreeSet<_> = parts.iter().copied().collect();
                parts.extend(roles);
            }
            "card_tower_08" if profession == "MEDIC" => {
                parts.push("MEDIC");
                multiply(stats, "healingScale", 1.1);
            }
            "card_tower_11" => parts.push("SNIPER"),
            "card_tower_12" => multiply(stats, "damageScale", 1.15),
            "card_tower_13" => multiply(stats, "damageScale", 1.2),
            "card_tower_14" => multiply(stats, "damageScale", 1. + 0.15 * self.casters as f64),
            "card_tower_15" if self.expensive.contains(&id) => multiply(stats, "costScale", 0.),
            "card_tower_16" if ranged(profession) => {
                multiply(stats, "damageScale", 1.1);
                resistance(stats, 0.1);
                if id != self.high && !self.copy.is_empty() {
                    parts.push(self.copy)
                }
            }
            "card_tower_17" => {
                let snipers = parts.iter().filter(|p| **p == "SNIPER").count();
                add(stats, "atkAdd", 200. * snipers as f64);
            }
            "card_tower_19" if profession == "TANK" => {
                let tanks = parts.iter().filter(|p| **p == "TANK").count();
                multiply(stats, "atkScale", 1. + 0.15 * tanks as f64);
            }
            "card_tower_20" => {
                add(stats, "attackSpeedAdd", 50.);
                add(stats, "spRecoveryAdd", 1.);
            }
            "card_tower_21" if id == self.front => multiply(stats, "maxHpScale", 2.),
            _ => {}
        }
    }
}
