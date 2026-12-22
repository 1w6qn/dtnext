use super::*;

const RECRUIT_EFFECT_STATE: &[&str] = &["rlv2", "run", "recruitEffects"];

pub(super) fn unavailable_once_relics(state: &mut PlayerState, ticket_index: &str) -> Vec<String> {
    let effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| json!({}));
    let mut slots = effects["onceSpent"].array_items()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if let Some(reservations) = effects["onceReserved"].as_object() {
        for (reserved_ticket, reserved_slots) in reservations {
            if reserved_ticket == ticket_index {
                continue;
            }
            slots.extend(
                reserved_slots.array_items()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    slots.sort();
    slots.dedup();
    slots
}

pub(super) fn reserved_limited_direct_tickets(state: &mut PlayerState, ticket_index: &str) -> i64 {
    crate::ext::ext_get(state, RECRUIT_EFFECT_STATE)
        .and_then(|effects| {
            effects.field_object("limitedDirect")
                .map(|tickets| {
                    tickets
                        .iter()
                        .filter(|(ticket, options)| {
                            ticket.as_str() != ticket_index
                                && options
                                    .as_array()
                                    .is_some_and(|options| !options.is_empty())
                        })
                        .count() as i64
                })
        })
        .unwrap_or(0)
}

pub(super) fn save_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    once_slots_by_option: &BTreeMap<String, Vec<String>>,
    limited_direct_options: &[String],
    replace_prefix: Option<&str>,
) -> RuleResult<bool> {
    if replace_prefix.is_none()
        && once_slots_by_option.is_empty()
        && limited_direct_options.is_empty()
    {
        return Ok(false);
    }
    let mut effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| {
        json!({
            "onceSpent": [],
            "onceReserved": {},
            "onceOptions": {},
            "limitedDirect": {},
        })
    });
    let before = effects.clone();
    let mut once_options = effects["onceOptions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut ticket_options = once_options
        .get(ticket_index)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        ticket_options.retain(|option, _| !option.starts_with(prefix));
    }
    for (option, slots) in once_slots_by_option {
        let mut option_slots = ticket_options
            .get(option)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for slot in slots {
            if !option_slots
                .iter()
                .any(|value| value.as_str() == Some(slot))
            {
                option_slots.push(json!(slot));
            }
        }
        ticket_options.insert(option.clone(), Value::Array(option_slots));
    }
    let mut reserved_slots = BTreeSet::new();
    for slots in ticket_options.values().filter_map(Value::as_array) {
        reserved_slots.extend(slots.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    if ticket_options.is_empty() {
        once_options.remove(ticket_index);
    } else {
        once_options.insert(ticket_index.to_owned(), Value::Object(ticket_options));
    }
    effects["onceOptions"] = Value::Object(once_options);

    let mut reservations = effects["onceReserved"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if reserved_slots.is_empty() {
        reservations.remove(ticket_index);
    } else {
        reservations.insert(
            ticket_index.to_owned(),
            Value::Array(reserved_slots.into_iter().map(Value::String).collect()),
        );
    }
    effects["onceReserved"] = Value::Object(reservations);

    let mut limited_direct = effects["limitedDirect"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut options = limited_direct
        .get(ticket_index)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        options.retain(|value| {
            !value
                .as_str()
                .is_some_and(|option| option.starts_with(prefix))
        });
    }
    for option in limited_direct_options {
        if !options.iter().any(|value| value.as_str() == Some(option)) {
            options.push(json!(option));
        }
    }
    if options.is_empty() {
        limited_direct.remove(ticket_index);
    } else {
        limited_direct.insert(ticket_index.to_owned(), Value::Array(options));
    }
    effects["limitedDirect"] = Value::Object(limited_direct);
    if before == effects {
        return Ok(false);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    Ok(true)
}

pub(super) fn finish_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    option_id: Option<&str>,
    recruited: bool,
) -> RuleResult {
    let Some(mut effects) = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE) else {
        return Ok(());
    };
    let once_slots = option_id
        .and_then(|option| {
            effects["onceOptions"]
                .get(ticket_index)
                .and_then(|options| options.get(option))
        })
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut once_spent = effects["onceSpent"].as_array().cloned().unwrap_or_default();
    if recruited {
        for slot in once_slots {
            if !once_spent.iter().any(|value| value == &slot) {
                once_spent.push(slot);
            }
        }
        effects["onceSpent"] = Value::Array(once_spent);
    }
    if let Some(reservations) = effects["onceReserved"].as_object_mut() {
        reservations.remove(ticket_index);
    }
    if let Some(options) = effects["onceOptions"].as_object_mut() {
        options.remove(ticket_index);
    }
    let limited_direct = effects["limitedDirect"]
        .get(ticket_index)
        .and_then(Value::as_array)
        .is_some_and(|options| {
            recruited
                && option_id.is_some_and(|option_id| {
                    options
                        .iter()
                        .any(|value| value.as_str() == Some(option_id))
                })
        });
    if let Some(options) = effects["limitedDirect"].as_object_mut() {
        options.remove(ticket_index);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    if limited_direct {
        let used = crate::ext::ext_get_i64(state, crate::rlv2::rogue_6_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0);
        crate::ext::ext_set_i64(
            state,
            crate::rlv2::rogue_6_bands::DIRECT_RECRUITS_USED,
            used.saturating_add(1),
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) mod rules {
    use std::collections::{BTreeMap, BTreeSet};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::RARITY_ENUM;
    use dtnext_rules_core::character::{
        CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, PATCH_INFOS_CONTAINER,
        record_profession,
    };
    use crate::ext::{ext_get, ext_set};
    use dtnext_rules_core::random::SeededRng;
    use crate::rlv2::buffs::{OperatorTarget, Phase, View, list_contains};
    use crate::rlv2::{RelicBuff, rng_below, rng_chance, seed};

    const TACTICAL_UPGRADES: &[&str] = &["rlv2", "run", "caerulaTacticalUpgrades"];

    const HOPE_REVISION: &[&str] = &["rlv2", "hopePricingRevision"];

    pub(in crate::rlv2) fn hope_pricing_revision(state: &mut PlayerState) -> i64 {
        crate::ext::ext_get_i64(state, HOPE_REVISION).unwrap_or(0)
    }

    pub fn enable_hope_pricing(state: &mut PlayerState) -> RuleResult {
        crate::ext::ext_set_i64(state, HOPE_REVISION, 3).map(|_| ())
    }

    /// 职业与分支必须来自同一形态，不能把不同形态的两个条件拼在一起。
    pub(in crate::rlv2) struct HopeProfession<'a> {
        pub template_id: &'a str,
        pub profession: Option<&'a str>,
        pub sub_profession: Option<String>,
    }

    pub(in crate::rlv2) fn alternative_hope_professions<'a>(
        pkg: &'a Package,
        char_id: &str,
        source: &Value,
        owner: Option<&mut PlayerState>,
    ) -> Vec<HopeProfession<'a>> {
        if char_id != "char_002_amiya" {
            return Vec::new();
        }
        let templates = pkg.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, char_id)
            .and_then(|patch| patch.list("TmplIds"));
        let mut owner = owner;
        dtnext_data::record::strings(templates)
            .filter(|id| *id != char_id)
            .filter(|id| {
                source["currentTmpl"].as_str() == Some(*id)
                    || source["tmpl"][*id].is_object()
                    || owner.as_deref_mut().is_some_and(|state| dtnext_rules_core::character::template_unlocked(state, pkg, id))
            })
            .filter_map(|id| {
                let row = pkg.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, id)?;
                Some(HopeProfession {
                    template_id: id,
                    profession: record_profession(pkg, &row),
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

    fn rogue_2_tactical_band(pkg: &Package, theme: &str, id: &str) -> bool {
        theme == "rogue_2" && View::new(theme).with_package(pkg).with_band(id)
            .selected(Phase::Recruit).rows("direct_upgrade").next().is_some()
    }

    pub(in crate::rlv2) fn freeze_tactical_upgrades(
        state: &mut PlayerState,
        pkg: &Package,
        band: &str,
    ) -> RuleResult<BTreeSet<String>> {
        if !rogue_2_tactical_band(pkg, "rogue_2", band) {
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
                let id = some_or!(char["charId"].as_str(), continue);
                let operator = some_or!(pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id), continue);
                let rarity = some_or!(operator.i64("Rarity"), continue);
                let profession = some_or!(record_profession(pkg, &operator), continue);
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
        let start = state.get_i64_or_zero(&["rlv2", "current", "game", "start"]);
        let mut rng = SeededRng::new(seed(start, "rogue_2", &format!("tactical-upgrade|{band}")));
        let mut upgraded = BTreeSet::new();
        // 每条 direct_upgrade 对适用职业分别抽样，重复条目不放回，单条的 count 共用一次判定。
        let operations = View::new("rogue_2").with_package(pkg).with_band(band).selected(Phase::Recruit);
        for buff in operations.rows("direct_upgrade") {
            let rarity = integer(buff, "rarity");
            let count = integer(buff, "count").max(0) as usize;
            let professions = some_or!(buff.label_value("profession"), continue);
            for profession in professions.split(',').map(str::trim) {
                let pool = some_or!(pools.get_mut(&(rarity, profession.to_owned())), continue);
                let selected: Vec<_> = (0..count.min(pool.len()))
                    .map(|_| {
                        let index = rng_below(&mut rng, pool.len());
                        pool.swap_remove(index)
                    })
                    .collect();
                if roll_chance(&mut rng, buff.num("pr")) {
                    upgraded.extend(selected);
                }
            }
        }
        ext_set(state, TACTICAL_UPGRADES, json!(upgraded))?;
        Ok(upgraded)
    }

    pub(in crate::rlv2) fn rogue_2_tactical_upgrades(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
    ) -> RuleResult<BTreeSet<String>> {
        if current["game"]["theme"].as_str() != Some("rogue_2") {
            return Ok(BTreeSet::new());
        }
        let band = current["inventory"]["relic"].object_values()
            .filter(|slot| slot["used"].as_bool() != Some(true))
            .filter_map(|slot| slot["id"].as_str())
            .find(|id| rogue_2_tactical_band(pkg, "rogue_2", id));
        match band {
            Some(id) => freeze_tactical_upgrades(state, pkg, id),
            None => Ok(BTreeSet::new()),
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub(in crate::rlv2) struct CandidateEffects {
        pub(in crate::rlv2) cost_delta: i64,
        pub(in crate::rlv2) direct_upgrade: bool,
        pub(in crate::rlv2) limited_direct_upgrade: bool,
        pub(in crate::rlv2) recruit_cost_once_slots: Vec<String>,
    }

    /// A candidate receives a quote, not a consumed collectible. The committed
    /// recruit operation marks only the selected once-slots and limited upgrade.
    enum Operation<'a> {
        Cost { delta: Option<i64>, once: bool },
        ProfessionUpgrade { target: &'a str },
        ChanceUpgrade { probability: Option<f64>, has_candidates: bool, limit: Option<i64> },
    }

    impl<'a> Operation<'a> {
        fn read(buff: &'a RelicBuff, upgrading: bool, location: Option<&str>) -> Option<Self> {
            let delta = buff.num("delta").map(|value| value as i64);
            Some(match (upgrading, buff.key.as_str()) {
                (false, "recruit_cost" | "recruit_cost_sub_profession")
                | (true, "upgrade_cost" | "upgrade_cost_sub_profession") => Self::Cost { delta, once: false },
                (false, "recruit_cost_zone") | (true, "upgrade_cost_zone") => {
                    let zones = buff.label_value("zone_list")?;
                    if !location.is_some_and(|zone| list_contains(zones, zone)) {
                        return None;
                    }
                    Self::Cost { delta, once: false }
                }
                (false, "recruit_cost_once") => Self::Cost { delta, once: true },
                (false, "dynamic_update") if buff.num("value").is_some_and(|value| value > 0.0) => {
                    Self::ProfessionUpgrade { target: buff.label_value("key")?.strip_prefix("recruit_upgrade_")? }
                }
                (false, "direct_upgrade" | "limited_direct_upgrade") => Self::ChanceUpgrade {
                    probability: buff.num("pr"),
                    has_candidates: buff.num("count").is_some_and(|count| count > 0.0),
                    limit: (buff.key == "limited_direct_upgrade").then(|| integer(buff, "limit")),
                },
                _ => return None,
            })
        }
    }

    pub(in crate::rlv2) fn candidate_effects(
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
        let theme = some_or!(current["game"]["theme"].as_str(), return CandidateEffects::default());
        let Some(operator) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
            return CandidateEffects::default();
        };

        let rarity = operator.i64("Rarity");
        let rarity_name = rarity.and_then(|value| pkg.enum_name(RARITY_ENUM, value));
        let profession = record_profession(pkg, &operator);
        let target = OperatorTarget {
            rarity,
            rarity_name,
            profession,
            sub_profession: operator.str("SubProfessionId"),
        };
        let definitions = View::new(theme).with_package(pkg);
        let relics = some_or!(current["inventory"]["relic"].as_object(), return CandidateEffects::default());

        let mut slots: Vec<_> = relics.iter().collect();
        slots.sort_by(|left, right| left.0.cmp(right.0));

        let mut result = CandidateEffects::default();
        if theme == "rogue_1"
            && rarity.is_some_and(|rarity| rarity >= 3)
            && current["player"]["cursor"]["zone"].as_i64().is_some_and(|floor| {
                crate::rlv2::rogue_1_battle::zone_has(current, &floor.to_string(), "variation_4")
            })
        {
            result.cost_delta = if upgrading { -1 } else { 1 };
        }
        let mut once_slots = BTreeSet::new();
        let mut strongest_profession: Option<(i64, Option<String>)> = None;
        let mut rng = SeededRng::new(deterministic_seed);

        for (slot_id, instance) in slots {
            if instance.field_bool("used") == Some(true) {
                continue;
            }
            let relic_id = some_or!(instance.field_str("id"), continue);
            if !relic_id.starts_with(theme) {
                continue;
            }
            let effective = crate::rlv2::content::effective_relic_id(pkg, current, relic_id);
            for buff in definitions.definition(Phase::Recruit, effective).into_buffs() {
                let discount = hope_discount(&buff);
                if !target.accepts(&buff)
                    && !(discount && alternative_professions.iter().any(|form| {
                        OperatorTarget {
                            profession: form.profession,
                            sub_profession: form.sub_profession.as_deref(),
                            ..target
                        }.accepts(&buff)
                    }))
                {
                    continue;
                }
                let Some(op) = Operation::read(&buff, upgrading, zone_id) else { continue };
                match op {
                    Operation::Cost { delta, once } => {
                        if once && excluded_once_slots.iter().any(|slot| slot == slot_id) {
                            continue;
                        }
                        let Some(delta) = delta else { continue };
                        let profession_only = buff.label_value("profession").is_some()
                            || buff.label_value("sub_profession").is_some();
                        if best_profession_only && discount && profession_only {
                            let single_use = once.then(|| slot_id.clone());
                            if strongest_profession.as_ref().is_none_or(|(best, prior)| {
                                delta < *best || (delta == *best && prior.is_some() && single_use.is_none())
                            }) {
                                strongest_profession = Some((delta, single_use));
                            }
                        } else {
                            result.cost_delta = result.cost_delta.saturating_add(delta);
                            if once {
                                once_slots.insert(slot_id.clone());
                            }
                        }
                    }
                    Operation::ProfessionUpgrade { target } => {
                        if rarity.is_some_and(|r| r >= 3)
                            && profession.is_some_and(|p| p.eq_ignore_ascii_case(target))
                        {
                            result.direct_upgrade = true;
                        }
                    }
                    Operation::ChanceUpgrade { probability, has_candidates, limit } => {
                        if result.direct_upgrade {
                            continue;
                        }
                        let eligible = match limit {
                            Some(max_uses) => limited_direct_used < max_uses,
                            None => !rogue_2_tactical_band(pkg, theme, relic_id),
                        };
                        if eligible && has_candidates && roll_chance(&mut rng, probability) {
                            result.direct_upgrade = true;
                            result.limited_direct_upgrade = limit.is_some();
                        }
                    }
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

    fn roll_chance(rng: &mut SeededRng, probability: Option<f64>) -> bool {
        probability.is_some_and(|p| rng_chance(rng, p.clamp(0.0, 1.0)))
    }

    fn integer(buff: &RelicBuff, key: &str) -> i64 {
        buff.num(key).unwrap_or_default() as i64
    }
}
