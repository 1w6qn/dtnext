use super::super::{no_stack, MAX_BOND_LAYERS};
use super::*;
use std::collections::BTreeSet;

pub(in super::super) fn record_survivor_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    characters: &Value,
) -> RuleResult {
    let survivors: BTreeSet<_> = characters
        .array_items()
        .filter_map(|row| {
            let id = i32::try_from(row["instanceId"].as_i64()?).ok()?;
            let unit = economy.characters.get(&id)?;
            (row["hpRatio"].as_u64()? > 0 && economy.is_deployed(unit.inst_id)).then_some(id)
        })
        .collect();
    for unit in economy.deployed() {
        for effect in garrison_effects(season, unit, "SERVER_BATTLE_FIN")
            .filter(|row| row.key == "SERVER_ADD_ACTIVATED_BOND_BY_ALIVE_CHAR")
        {
            let layers = (survivors.len() as i32)
                .saturating_mul(effect.number("count")?)
                .min(effect.number("max_count")?);
            add_layers(
                season,
                bonds,
                economy.intrinsic.ids(season, &unit.chess_id),
                layers,
            );
        }
    }
    Ok(())
}

pub(in super::super) fn convert_temporary_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
) -> RuleResult {
    for unit in economy.deployed() {
        for effect in garrison_effects(season, unit, "SERVER_BATTLE_FIN") {
            let limit = match effect.key {
                "SERVER_CONVERT_TEMP_BOND" => effect.number("count")?,
                "SERVER_CONVERT_TEMP_BOND_BY_BOND_CHAR" => {
                    let counted_bond = effect.text("bond2")?;
                    let count = economy
                        .deployed()
                        .filter(|unit| {
                            economy
                                .intrinsic
                                .has_bond(season, &unit.chess_id, counted_bond)
                        })
                        .count();
                    (count as i32).saturating_mul(effect.number("count")?)
                }
                _ => continue,
            };
            let id = effect.text("bond")?;
            if let Some(status) = bonds.get_mut(id).filter(|_| !no_stack(season, id)) {
                let layers = status.stack_tmp_cnt.min(limit).max(0);
                status.stack_tmp_cnt -= layers;
                status.stack_persist_cnt = status
                    .stack_persist_cnt
                    .saturating_add(layers)
                    .min(MAX_BOND_LAYERS);
            }
        }
    }
    Ok(())
}
