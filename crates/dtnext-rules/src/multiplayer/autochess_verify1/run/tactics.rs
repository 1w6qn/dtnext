use super::{Catalog, Run, text};
use rand::seq::SliceRandom;

pub(super) fn talents(run: &Run, catalog: &Catalog) -> Vec<String> {
    let exclusive = match run.round {
        3 => None,
        6 | 10 => {
            let band = &catalog.activity["bandDataListDict"][&run.band_id];
            let tier = if run.round == 6 { 1 } else { 2 };
            Some(format!("{}_{tier}", text(band, "initialEffectId")))
        }
        _ => return Vec::new(),
    };
    let candidates: Vec<_> = catalog.activity["effectInfoDataDict"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, row)| {
            if row["effectType"] != "ALLY" || run.has_talent(id) {
                return false;
            }
            let is_gear_choice = gear_pool(catalog, id).is_some();
            match &exclusive {
                None => is_gear_choice,
                Some(exclusive) => {
                    id == &exclusive || (id.starts_with("aceffect_ally_") && !is_gear_choice)
                }
            }
        })
        .map(|(id, _)| id.as_str())
        .collect();
    candidates
        .choose_multiple(&mut run.rng(2), 3)
        .map(|&id| id.to_owned())
        .collect()
}

pub(super) fn enemy_tactic(run: &Run, catalog: &Catalog) -> Option<String> {
    if !matches!(run.round, 3 | 4 | 5 | 7 | 8) && (run.round < 10 || run.round % 2 != 0) {
        return None;
    }
    let force = run.forces.get(run.force())?;
    if force.hp == 0
        || force
            .effects
            .iter()
            .any(|effect| effect["startRound"] == run.round)
    {
        return None;
    }
    let rows = catalog.activity["effectInfoDataDict"].as_object()?;
    let initial = force
        .effects
        .iter()
        .filter(|effect| {
            rows.get(text(effect, "effectId"))
                .is_some_and(|row| row["isMainEnemyEffect"] == true)
        })
        .count()
        < 2;
    let candidates: Vec<_> = rows
        .iter()
        .filter(|(id, row)| {
            row["effectType"] == "ENEMY"
                && row["isMainEnemyEffect"] == initial
                && (!initial
                    || !force
                        .effects
                        .iter()
                        .any(|effect| effect["effectId"] == id.as_str()))
        })
        .map(|(id, _)| id.as_str())
        .collect();
    candidates.choose(&mut run.rng(3)).map(|&id| id.to_owned())
}

fn gear_pool<'a>(catalog: &'a Catalog, effect_id: &str) -> Option<&'a str> {
    catalog.activity["effectBuffInfoDataDict"][effect_id]
        .as_array()?
        .iter()
        .filter(|buff| buff["key"] == "acbuff_global_pool")
        .filter_map(|buff| buff["blackboard"].as_array())
        .flatten()
        .filter(|entry| entry["key"] == "pool")
        .filter_map(|entry| entry["valueStr"].as_str())
        .find(|pool| pool.starts_with("pool_equip_3_"))
}

pub(super) fn talent_gear(catalog: &Catalog, effect_id: &str) -> Option<&'static str> {
    match gear_pool(catalog, effect_id)? {
        "pool_equip_3_1" => Some("chess_item_5_06_e_a"),
        "pool_equip_3_2" => Some("chess_item_5_07_e_a"),
        "pool_equip_3_3" => Some("chess_item_5_08_e_a"),
        "pool_equip_3_4" => Some("chess_item_6_01_e_a"),
        "pool_equip_3_5" => Some("chess_item_6_02_e_a"),
        "pool_equip_3_6" => Some("chess_item_6_03_e_a"),
        _ => None,
    }
}
