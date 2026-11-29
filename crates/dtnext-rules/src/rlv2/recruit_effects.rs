//! Recruit and promotion buffs on held roguelike relics.

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER};
use crate::ext::{ext_get, ext_set};
use crate::workshop_synth::SeededRng;

use super::{RelicBuff, relic_buffs, rng_below, rng_chance, seed};

const RARITY_ENUM: &str = "enum__Torappu_RarityRank";
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionID";
const TACTICAL_UPGRADES: &[&str] = &["rlv2", "run", "caerulaTacticalUpgrades"];

const HOPE_REVISION: &[&str] = &["rlv2", "hopePricingRevision"];

pub(super) fn hope_pricing_revision(state: &mut PlayerState) -> i64 {
    crate::ext::ext_get_i64(state, HOPE_REVISION).unwrap_or(0)
}

pub(crate) fn enable_hope_pricing(state: &mut PlayerState) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, HOPE_REVISION, 3).map(|_| ())
}

fn profession<'a>(pkg: &'a Package, operator: &Record<'_>) -> Option<&'a str> {
    operator
        .i64("Profession")
        .filter(|mask| mask.count_ones() == 1)
        .and_then(|mask| pkg.enum_name(PROFESSION_ENUM, i64::from(mask.trailing_zeros())))
}

/// 职业与分支必须来自同一形态，不能把不同形态的两个条件拼在一起。
pub(super) struct HopeProfession<'a> {
    pub template_id: &'a str,
    pub mask: i64,
    pub profession: Option<&'a str>,
    pub sub_profession: Option<String>,
}

pub(super) fn alternative_hope_professions<'a>(
    pkg: &'a Package,
    char_id: &str,
    source: &Value,
    owner: Option<&mut PlayerState>,
) -> Vec<HopeProfession<'a>> {
    if char_id != "char_002_amiya" {
        return Vec::new();
    }
    let Some(templates) = pkg.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, char_id)
        .and_then(|patch| patch.list("TmplIds")) else { return Vec::new(); };
    let mut owner = owner;
    (0..templates.len())
        .filter_map(|i| templates.str(i))
        .filter(|id| *id != char_id)
        .filter(|id| {
            source["currentTmpl"].as_str() == Some(*id)
                || source["tmpl"][*id].is_object()
                || owner.as_deref_mut().is_some_and(|state| crate::char_ops::template_unlocked(state, pkg, id))
        })
        .filter_map(|id| {
            let row = pkg.record(CHAR_PATCH_TABLE, "PatchChars", id)?;
            Some(HopeProfession {
                template_id: id,
                mask: row.i64("Profession").unwrap_or_default(),
                profession: profession(pkg, &row),
                sub_profession: row.str("SubProfessionId").map(str::to_owned),
            })
        })
        .collect()
}

fn hope_discount(buff: &RelicBuff) -> bool {
    matches!(buff.key.as_str(),
        "recruit_cost" | "upgrade_cost" | "recruit_cost_sub_profession" | "upgrade_cost_sub_profession"
        | "recruit_cost_zone" | "upgrade_cost_zone" | "recruit_cost_once")
        && buff.num("delta").is_some_and(|delta| delta < 0.)
}

fn caerula_tactical_band(id: &str) -> bool {
    matches!(
        id,
        "rogue_2_band_5" | "rogue_2_band_6" | "rogue_2_band_7" | "rogue_2_band_8"
    )
}

pub(super) fn freeze_caerula_tactical_upgrades(
    state: &mut PlayerState,
    pkg: &Package,
    band: &str,
) -> Result<BTreeSet<String>, RuleError> {
    if !caerula_tactical_band(band) {
        return Ok(BTreeSet::new());
    }
    if let Some(Value::Array(saved)) = ext_get(state, TACTICAL_UPGRADES) {
        return Ok(saved
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect());
    }

    let mut roster = BTreeMap::<(i64, String), BTreeSet<String>>::new();
    if let Some(Value::Object(chars)) = state.get(&["troop", "chars"]) {
        for char in chars
            .values()
            .filter(|char| char["evolvePhase"].as_i64() == Some(2))
        {
            let Some(id) = char["charId"].as_str() else {
                continue;
            };
            let Some(operator) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id) else {
                continue;
            };
            let Some(rarity) = operator.i64("Rarity") else {
                continue;
            };
            let Some(profession) = profession(pkg, &operator) else {
                continue;
            };
            roster
                .entry((rarity + 1, profession.to_owned()))
                .or_default()
                .insert(id.to_owned());
        }
    }
    let mut pools: BTreeMap<_, Vec<_>> = roster
        .into_iter()
        .map(|(class, ids)| (class, ids.into_iter().collect()))
        .collect();
    let start = state
        .get_i64(&["rlv2", "current", "game", "start"])
        .unwrap_or_default();
    let mut rng = SeededRng::new(seed(start, "rogue_2", &format!("tactical-upgrade|{band}")));
    let mut upgraded = BTreeSet::new();
    // 每条 direct_upgrade 对适用职业分别抽样，重复条目不放回，单条的 count 共用一次判定。
    for buff in relic_buffs(pkg, "rogue_2", band)
        .into_iter()
        .flatten()
        .filter(|buff| buff.key == "direct_upgrade")
    {
        let rarity = integer(&buff, "rarity");
        let count = integer(&buff, "count").max(0) as usize;
        let Some(professions) = buff.text("profession") else {
            continue;
        };
        for profession in professions.split(',').map(str::trim) {
            let Some(pool) = pools.get_mut(&(rarity, profession.to_owned())) else {
                continue;
            };
            let selected: Vec<_> = (0..count.min(pool.len()))
                .map(|_| {
                    let index = rng_below(&mut rng, pool.len());
                    pool.swap_remove(index)
                })
                .collect();
            if roll_chance(&mut rng, &buff) {
                upgraded.extend(selected);
            }
        }
    }
    ext_set(state, TACTICAL_UPGRADES, json!(upgraded))?;
    Ok(upgraded)
}

pub(super) fn caerula_tactical_upgrades(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
) -> Result<BTreeSet<String>, RuleError> {
    if current["game"]["theme"].as_str() != Some("rogue_2") {
        return Ok(BTreeSet::new());
    }
    let band = current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|slots| slots.values())
        .filter(|slot| slot["used"].as_bool() != Some(true))
        .filter_map(|slot| slot["id"].as_str())
        .find(|id| caerula_tactical_band(id));
    match band {
        Some(id) => freeze_caerula_tactical_upgrades(state, pkg, id),
        None => Ok(BTreeSet::new()),
    }
}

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
    alternative_professions: &[HopeProfession<'_>],
    best_profession_only: bool,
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
    let profession = profession(pkg, &operator);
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
    let mut strongest_profession: Option<(i64, Option<String>)> = None;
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
            let base_matches = matches_operator(buff, rarity, rarity_name, profession, sub_profession);
            if !base_matches
                && !(hope_discount(buff) && alternative_professions.iter().any(|form| {
                    matches_operator(buff, rarity, rarity_name, form.profession, form.sub_profession.as_deref())
                }))
            {
                continue;
            }

            if best_profession_only && hope_discount(buff)
                && (buff.text("profession").is_some() || buff.text("sub_profession").is_some())
            {
                let applicable = match (upgrading, buff.key.as_str()) {
                    (false, "recruit_cost" | "recruit_cost_sub_profession")
                    | (true, "upgrade_cost" | "upgrade_cost_sub_profession") => true,
                    (false, "recruit_cost_zone") | (true, "upgrade_cost_zone") => zone_matches(buff, zone_id),
                    (false, "recruit_cost_once") => !excluded_once_slots.iter().any(|slot| slot == slot_id),
                    _ => false,
                };
                if applicable {
                    let delta = buff.num("delta").unwrap_or_default() as i64;
                    let single_use = (buff.key == "recruit_cost_once").then(|| slot_id.clone());
                    // 同价优先使用常驻减免，不浪费一次性藏品。
                    if strongest_profession.as_ref().is_none_or(|(best, prior)| {
                        delta < *best || (delta == *best && prior.is_some() && single_use.is_none())
                    }) {
                        strongest_profession = Some((delta, single_use));
                    }
                }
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
                "direct_upgrade"
                    if !upgrading && !result.direct_upgrade && !caerula_tactical_band(relic_id) =>
                {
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

    if let Some((delta, single_use)) = strongest_profession {
        result.cost_delta = result.cost_delta.saturating_add(delta);
        once_slots.extend(single_use);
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
