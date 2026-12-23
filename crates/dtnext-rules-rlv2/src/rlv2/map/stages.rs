//! Native stage identities. Keep package iteration order for existing draw streams.
use super::*;
use crate::rlv2::content::RelicBuff;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::rlv2) fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    let elite = prefix.split_once("_e_").and_then(|(theme, route)| {
        let number = theme.strip_prefix("ro")?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some((theme, route))
    });
    let Some((theme, route)) = elite else {
        return crate::rlv2::content::stage_pool(detail, prefix);
    };

    // A normal-stage route becomes an elite candidate only through a real link.
    // Encounter/trial stages use roN_t_ rather than roN_n_t_.
    let base_prefix = if route.is_empty() {
        None
    } else if route.starts_with("t_") {
        Some(format!("{theme}_{route}"))
    } else {
        Some(format!("{theme}_n_{route}"))
    };
    let normal_stages: BTreeSet<_> = detail.records("Stages").filter_map(|entry| {
        let id = entry.str("Key")?;
        let stage = entry.table("Value")?;
        (stage.i64_or_zero("IsElite") == 0 && stage.i64_or_zero("IsBoss") == 0
            && base_prefix.as_ref().is_none_or(|path| id.starts_with(path))).then_some(id)
    }).collect();
    detail.records("Stages").filter_map(|entry| {
        let id = entry.str("Key")?;
        let stage = entry.table("Value")?;
        let normal = stage.nonempty_str("LinkedStageId")?;
        (stage.i64_or_zero("IsElite") != 0
            && normal_stages.contains(normal)
            // A full emergency pool retains the older family boundary.
            && (!route.is_empty() || id.starts_with(prefix)))
            .then(|| id.to_owned())
    }).collect()
}

/// Reverse the authored ending-icon join only for a real boss and one unambiguous ending.
pub(in crate::rlv2) fn stage_ending(detail: &Record<'_>, stage: &str) -> Option<String> {
    let row = detail.dict_record("Stages", stage)?;
    if row.i64_or_zero("IsBoss") == 0 { return None; }
    let icon = row.nonempty_str("SpecialNodeId")?;
    let mut linked = detail.records("Endings").filter_map(|entry| {
        (entry.table("Value")?.nonempty_str("BossIconId") == Some(icon)).then(|| entry.str("Key")).flatten()
    });
    let id = linked.next()?;
    linked.next().is_none().then(|| id.to_owned())
}

/// A deterministic change_stage row is not a weighted reroll. Reject mixed or
/// ambiguous destinations instead of rearranging a previously published route.
pub(in crate::rlv2) fn change_stage(detail: &Record<'_>, buffs: &[RelicBuff], from: &str) -> Option<String> {
    if !native_boss(detail, from) { return None; }
    let mut destinations = buffs.iter().filter(|buff| buff.key == "change_stage" && buff.label_value("from") == Some(from));
    let to = destinations.next()?.label_value("to")?;
    (native_boss(detail, to) && destinations.all(|row| row.label_value("to") == Some(to))).then(|| to.to_owned())
}

#[derive(Default)]
struct WeightedStages<'a> {
    choices: Vec<(&'a str, f64)>,
    invalid: bool,
}

fn native_boss(detail: &Record<'_>, id: &str) -> bool {
    detail.dict_record("Stages", id).is_some_and(|row| row.i64_or_zero("IsBoss") != 0)
}

/// Apply the selected map Buff only during first publication. Both map views share
/// the single selected stage, and a hidden stage is not added to the public view.
pub(in crate::rlv2) fn bind_boss_variants(
    detail: &Record<'_>, public_zone: &mut Value, truth_zone: Option<&mut Value>,
    buffs: &[RelicBuff], seed: u64, zone: i64,
) {
    let mut pools = BTreeMap::<&str, WeightedStages<'_>>::new();
    for buff in buffs.iter().filter(|row| row.key == "reroll_stage_id") {
        let Some(from) = buff.label_value("from") else { continue };
        let pool = pools.entry(from).or_default();
        if let (Some(to), Some(weight)) = (buff.label_value("to"), buff.num("weight")) {
            if weight.is_finite() && weight > 0.0 && native_boss(detail, from) && native_boss(detail, to)
                && !pool.choices.iter().any(|(bound, _)| *bound == to)
            {
                pool.choices.push((to, weight));
                continue;
            }
        }
        // Do not renormalize a malformed group and accidentally promote a variant.
        pool.invalid = true;
    }
    let Some(nodes) = public_zone.get_mut("nodes").and_then(Value::as_object_mut) else { return };
    let mut truth_nodes = truth_zone.and_then(|truth| truth.get_mut("nodes")).and_then(Value::as_object_mut);
    for (node_id, public) in nodes {
        let mut truth = truth_nodes.as_deref_mut().and_then(|nodes| nodes.get_mut(node_id));
        let Some(base) = truth.as_deref().and_then(|node| node.field_str("stage"))
            .or_else(|| public.field_str("stage")) else { continue };
        let Some(pool) = pools.get(base).filter(|pool| !pool.invalid && !pool.choices.is_empty()) else { continue };
        let total: f64 = pool.choices.iter().map(|(_, weight)| weight).sum();
        if !total.is_finite() { continue; }
        let mut roll = Rng::new(seed, &format!("map|native_boss_variant|{zone}|{node_id}|{base}")).next_f64() * total;
        let selected = pool.choices.iter().find_map(|&(id, weight)| {
            if roll < weight { Some(id) } else { roll -= weight; None }
        }).unwrap_or(pool.choices.last().expect("nonempty native pool").0);
        if selected == base { continue; }
        if public.field_str("stage").is_some() {
            public["stage"] = json!(selected);
        }
        if let Some(node) = truth.as_mut() {
            if node.field_str("stage").is_some() {
                node["stage"] = json!(selected);
            }
        }
    }
}

pub(in crate::rlv2) mod bosses {
    //! Resolve catalog route references against the selected theme. An ending icon is
    //! a join key, not a stage ID. Ambiguous links do not produce a stage.
    use crate::rlv2::map::*;

    fn boss_rows<'a>(detail: &Record<'a>, theme: &str) -> Vec<(&'a str, &'a str, Record<'a>)> {
        let prefix = format!("ro{}_b_", theme_number(theme));
        detail
            .records("Stages")
            .filter_map(|row| {
                let id = row.str("Key")?;
                let n = id.strip_prefix(prefix.as_str())?;
                let (ordinal, variant) = n.split_once('_').unwrap_or((n, ""));
                let value = row.table("Value")?;
                (value.i64_or_zero("IsBoss") > 0
                    && !ordinal.is_empty()
                    && ordinal.bytes().all(|c| c.is_ascii_digit()))
                .then_some((id, variant, value))
            })
            .collect()
    }

    pub(in crate::rlv2) fn middle(detail: &Record<'_>, theme: &str, include_b: bool) -> Vec<String> {
        boss_rows(detail, theme)
            .into_iter()
            .filter(|(_, variant, row)| {
                (variant.is_empty() || (include_b && *variant == "b"))
                    && if theme == "rogue_1" {
                        row.str("SpecialNodeId").is_none_or(str::is_empty)
                    } else {
                        row.str("Code") == Some("ISW-NO")
                    }
            })
            .map(|(id, _, _)| id.to_owned())
            .collect()
    }

    fn match_ending<'a>(
        rows: &[(&'a str, &str, Record<'a>)],
        detail: &Record<'a>,
        ending: &str,
        variant: &str,
        when_unlinked: Option<&str>,
    ) -> Option<String> {
        let icon = detail
            .dict_record("Endings", ending)?
            .str("BossIconId")
            .filter(|s| !s.is_empty());
        let mut matches = rows.iter().filter(|(id, edition, row)| {
            *edition == variant
                && match icon {
                    Some(icon) => row.str("SpecialNodeId") == Some(icon),
                    None => when_unlinked.is_some_and(|base| {
                        if variant.is_empty() {
                            *id == base
                        } else {
                            *id == format!("{base}_{variant}")
                        }
                    }),
                }
        });
        let (id, _, _) = matches.next()?;
        matches.next().is_none().then(|| (*id).to_owned())
    }

    pub(in crate::rlv2) fn linked_ending(
        detail: &Record<'_>,
        theme: &str,
        ending: &str,
    ) -> Option<String> {
        match_ending(&boss_rows(detail, theme), detail, ending, "", None)
    }

    pub(in crate::rlv2) fn ending(
        cols: &ColumnMaps,
        detail: &Record<'_>,
        theme: &str,
        route: &str,
        variant: &str,
    ) -> Option<Vec<String>> {
        let bindings = cols.ending_routes.get(theme)?.get(route)?;
        let rows = boss_rows(detail, theme);
        bindings
            .iter()
            .map(|binding| {
                match_ending(
                    &rows,
                    detail,
                    &binding.ending,
                    variant,
                    binding.when_unlinked.as_deref(),
                )
            })
            .collect()
    }
}
