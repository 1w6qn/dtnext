//! Pure resolution of recruit and promotion buffs on held roguelike relics.

use std::collections::BTreeSet;

use dtnext_data::Package;
use serde_json::Value;

use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::workshop_synth::SeededRng;

use super::{relic_buffs, rng_chance, RelicBuff};

const RARITY_ENUM: &str = "enum__Torappu_RarityRank";
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionID";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CandidateEffects {
    pub(super) cost_delta: i64,
    pub(super) direct_upgrade: bool,
    pub(super) limited_direct_upgrade: bool,
    pub(super) recruit_cost_once_slots: Vec<String>,
}

/// Resolves content-pack modifiers for one operator candidate.
///
/// The caller supplies a stable seed and the number of successful limited direct upgrades
/// already used in this run. One-shot relic slot IDs are returned for consumption only after
/// the candidate is actually recruited.
pub(super) fn candidate_effects(
    pkg: &Package,
    current: &Value,
    char_id: &str,
    upgrading: bool,
    zone_id: Option<&str>,
    deterministic_seed: u64,
    limited_direct_used: i64,
    excluded_once_slots: &[String],
) -> CandidateEffects {
    let Some(theme) = current.pointer("/game/theme").and_then(Value::as_str) else {
        return CandidateEffects::default();
    };
    let Some(operator) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return CandidateEffects::default();
    };

    let rarity = operator.i64("Rarity");
    let rarity_name = rarity.and_then(|value| pkg.enum_name(RARITY_ENUM, value));
    let profession = operator
        .i64("Profession")
        .filter(|mask| mask.count_ones() == 1)
        .and_then(|mask| pkg.enum_name(PROFESSION_ENUM, i64::from(mask.trailing_zeros())));
    let sub_profession = operator.str("SubProfessionId");
    let Some(relics) = current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
    else {
        return CandidateEffects::default();
    };

    let mut slots: Vec<_> = relics.iter().collect();
    slots.sort_by(|left, right| left.0.cmp(right.0));

    let mut result = CandidateEffects::default();
    if theme == "rogue_1"
        && rarity.is_some_and(|rarity| rarity >= 3)
        && current["player"]["cursor"]["zone"].as_i64().is_some_and(|floor| {
            super::phantom_battle::zone_has(current, &floor.to_string(), "variation_4")
        })
    {
        result.cost_delta = if upgrading { -1 } else { 1 };
    }
    let mut once_slots = BTreeSet::new();
    let mut rng = SeededRng::new(deterministic_seed);

    for (slot_id, instance) in slots {
        if instance.get("used").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(relic_id) = instance.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !relic_id.starts_with(theme) {
            continue;
        }
        let Some(buffs) = relic_buffs(pkg, theme, relic_id) else {
            continue;
        };

        for buff in &buffs {
            if !matches_operator(buff, rarity, rarity_name, profession, sub_profession) {
                continue;
            }

            match buff.key.as_str() {
                "recruit_cost" if !upgrading => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "upgrade_cost" if upgrading => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "recruit_cost_sub_profession" if !upgrading => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "upgrade_cost_sub_profession" if upgrading => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "recruit_cost_zone" if !upgrading && zone_matches(buff, zone_id) => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "upgrade_cost_zone" if upgrading && zone_matches(buff, zone_id) => {
                    add_delta(&mut result.cost_delta, buff.num("delta"));
                }
                "recruit_cost_once" if !upgrading => {
                    if !excluded_once_slots.iter().any(|slot| slot == slot_id) {
                        if let Some(delta) = buff.num("delta") {
                            add_delta(&mut result.cost_delta, Some(delta));
                            once_slots.insert(slot_id.clone());
                        }
                    }
                }
                "dynamic_update" if !upgrading => {
                    if rarity.is_some_and(|rarity| rarity >= 3)
                        && dynamic_update_matches(buff, profession)
                    {
                        result.direct_upgrade = true;
                    }
                }
                "direct_upgrade" if !upgrading && !result.direct_upgrade => {
                    if has_candidate_count(buff) && roll_chance(&mut rng, buff) {
                        result.direct_upgrade = true;
                    }
                }
                "limited_direct_upgrade"
                    if !upgrading
                        && !result.direct_upgrade
                        && limited_direct_used < integer(buff, "limit") =>
                {
                    if has_candidate_count(buff) && roll_chance(&mut rng, buff) {
                        result.direct_upgrade = true;
                        result.limited_direct_upgrade = true;
                    }
                }
                _ => {}
            }
        }
    }

    result.recruit_cost_once_slots = once_slots.into_iter().collect();
    result
}

fn matches_operator(
    buff: &RelicBuff,
    rarity: Option<i64>,
    rarity_name: Option<&str>,
    profession: Option<&str>,
    sub_profession: Option<&str>,
) -> bool {
    if let Some(values) = buff.text("rarity") {
        let matches = values.split(',').map(str::trim).any(|value| {
            value
                .parse::<i64>()
                .ok()
                .is_some_and(|value| Some(value) == rarity)
                || rarity_name.is_some_and(|name| name == value)
        });
        if !matches {
            return false;
        }
    } else if let Some(value) = buff.num("rarity") {
        if rarity != Some(value as i64 - 1) {
            return false;
        }
    }

    if let Some(values) = buff.text("profession") {
        if !profession.is_some_and(|name| contains_value(&values, name)) {
            return false;
        }
    }
    if let Some(values) = buff.text("sub_profession") {
        if !sub_profession.is_some_and(|name| contains_value(&values, name)) {
            return false;
        }
    }

    true
}

fn contains_value(values: &str, expected: &str) -> bool {
    values
        .split(',')
        .map(str::trim)
        .any(|value| value.eq_ignore_ascii_case(expected))
}

fn zone_matches(buff: &RelicBuff, zone_id: Option<&str>) -> bool {
    let Some(zones) = buff.text("zone_list") else {
        return false;
    };
    zone_id.is_some_and(|zone| contains_value(&zones, zone))
}

fn dynamic_update_matches(buff: &RelicBuff, profession: Option<&str>) -> bool {
    let Some(key) = buff.text("key") else {
        return false;
    };
    let Some(target) = key.strip_prefix("recruit_upgrade_") else {
        return false;
    };
    buff.num("value").is_some_and(|value| value > 0.0)
        && profession.is_some_and(|name| name.eq_ignore_ascii_case(target))
}

fn has_candidate_count(buff: &RelicBuff) -> bool {
    buff.num("count").is_some_and(|count| count > 0.0)
}

fn roll_chance(rng: &mut SeededRng, buff: &RelicBuff) -> bool {
    let Some(probability) = buff.num("pr") else {
        return false;
    };
    rng_chance(rng, probability.clamp(0.0, 1.0))
}

fn integer(buff: &RelicBuff, key: &str) -> i64 {
    buff.num(key).unwrap_or_default() as i64
}

fn add_delta(total: &mut i64, delta: Option<f64>) {
    if let Some(delta) = delta {
        *total = total.saturating_add(delta as i64);
    }
}
