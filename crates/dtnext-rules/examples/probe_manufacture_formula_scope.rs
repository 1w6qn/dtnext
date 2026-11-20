use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_rules::{ext, room_speed};
use dtnext_state::PlayerState;
use serde_json::{json, Map};

fn has_buff(package: &Package, char_id: &str, wanted: &str) -> bool {
    let Some(character) = package.record("building_data", "Chars", char_id) else {
        return false;
    };
    let Some(slots) = character.list("BuffChar") else {
        return false;
    };
    (0..slots.len()).any(|index| {
        slots
            .table(index)
            .and_then(|slot| slot.list("BuffData"))
            .is_some_and(|data| {
                (0..data.len()).any(|entry| {
                    data.table(entry)
                        .and_then(|row| row.str("BuffId"))
                        == Some(wanted)
                })
            })
    })
}

fn find_char(package: &Package, buff: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "Chars")
        .context("missing building_data.Chars")?;
    ids.sort();
    ids.into_iter()
        .find(|id| has_buff(package, id, buff))
        .ok_or_else(|| anyhow::anyhow!("no character owns {buff}"))
}

fn find_formula(package: &Package, buff_type: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "ManufactFormulas")
        .context("missing building_data.ManufactFormulas")?;
    ids.sort();
    ids.into_iter()
        .find(|id| {
            package
                .record("building_data", "ManufactFormulas", id)
                .and_then(|row| row.str("BuffType"))
                == Some(buff_type)
        })
        .ok_or_else(|| anyhow::anyhow!("no formula of type {buff_type}"))
}

fn project(package: &Package, char_id: &str, formula: &str, scoped: bool) -> Result<f64> {
    let mut room_slots = Map::new();
    room_slots.insert(
        "m0".into(),
        json!({ "roomId": "MANUFACTURE", "level": 3, "state": 2, "charInstIds": [1] }),
    );
    let save = json!({
        "building": {
            "chars": { "1": { "ap": 8_640_000 } },
            "roomSlots": room_slots,
            "rooms": { "MANUFACTURE": { "m0": { "formulaId": formula, "buff": {} } } }
        },
        "troop": { "chars": { "1": { "charId": char_id, "level": 90, "evolvePhase": 2 } } }
    });
    let mut state = PlayerState::from_save_str(&save.to_string())?;
    ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
    if scoped {
        ext::ext_set_i64(
            &mut state,
            &["building", "manufactureFormulaSpeedScopeSince"],
            1,
        )?;
    }
    room_speed::apply_room_speed_projection(&mut state, Some(package))?;
    Ok(state
        .get_f64(&["building", "rooms", "MANUFACTURE", "m0", "buff", "speed"])
        .unwrap_or(0.0))
}

fn main() -> Result<()> {
    let package_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into());
    let package = Package::open(package_path)?;
    let char_id = find_char(&package, "manu_formula_spd[000]")?;
    let skill = package
        .record("building_data", "Buffs", "manu_formula_spd[000]")
        .context("missing manu_formula_spd[000]")?;
    let character = package
        .record("building_data", "Chars", &char_id)
        .context("missing probe character")?;
    let mut skill_rows = Vec::new();
    if let Some(slots) = character.list("BuffChar") {
        for slot_index in 0..slots.len() {
            let Some(data) = slots
                .table(slot_index)
                .and_then(|slot| slot.list("BuffData"))
            else {
                continue;
            };
            for row_index in 0..data.len() {
                if let Some(buff_id) = data
                    .table(row_index)
                    .and_then(|row| row.str("BuffId"))
                {
                    skill_rows.push(buff_id.to_string());
                }
            }
        }
    }
    let targets = skill
        .list("Targets")
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.str(index).map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let exp = find_formula(&package, "M_EXP")?;
    let gold = find_formula(&package, "M_GOLD")?;
    println!("operator={char_id} skill_rows={skill_rows:?} skill_targets={targets:?} skill_description={:?} exp_formula={exp} gold_formula={gold}", skill.str("Description"));
    let formula_types = package
        .keys("building_data", "ManufactFormulas")
        .unwrap_or_default()
        .iter()
        .filter_map(|id| {
            package
                .record("building_data", "ManufactFormulas", id)
                .and_then(|row| row.str("BuffType"))
                .map(str::to_string)
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut formula_skill_targets = std::collections::BTreeSet::new();
    for id in package
        .keys("building_data", "Buffs")
        .unwrap_or_default()
        .into_iter()
        .filter(|id| id.starts_with("manu_formula_spd"))
    {
        let Some(list) = package
            .record("building_data", "Buffs", &id)
            .and_then(|row| row.list("Targets"))
        else {
            continue;
        };
        for index in 0..list.len() {
            if let Some(target) = list.str(index) {
                formula_skill_targets.insert(target.to_string());
            }
        }
    }
    println!("formula_types={formula_types:?} skill_targets={formula_skill_targets:?}");
    let baseline_exp = project(&package, &char_id, &exp, false)?;
    let baseline_gold = project(&package, &char_id, &gold, false)?;
    let scoped_exp = project(&package, &char_id, &exp, true)?;
    let scoped_gold = project(&package, &char_id, &gold, true)?;
    let rollback_exp = project(&package, &char_id, &exp, false)?;
    let rollback_gold = project(&package, &char_id, &gold, false)?;
    println!("BASELINE exp={baseline_exp:.4} gold={baseline_gold:.4}");
    println!("MODIFIED exp={scoped_exp:.4} gold={scoped_gold:.4}");
    println!("ROLLBACK exp={rollback_exp:.4} gold={rollback_gold:.4}");
    if (scoped_exp - baseline_exp).abs() > 1e-9 || scoped_gold >= baseline_gold {
        bail!("formula-specific skill was not removed from the mismatched recipe");
    }
    if (rollback_exp - baseline_exp).abs() > 1e-9
        || (rollback_gold - baseline_gold).abs() > 1e-9
    {
        bail!("rollback behavior differs from baseline");
    }
    Ok(())
}
