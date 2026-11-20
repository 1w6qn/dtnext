use anyhow::{Context, Result};
use dtnext_data::Package;
use dtnext_rules::{ext, mood};
use dtnext_state::PlayerState;
use serde_json::{json, Map};

fn owns_buff(package: &Package, char_id: &str, wanted: &str) -> bool {
    package
        .record("building_data", "Chars", char_id)
        .and_then(|character| character.list("BuffChar"))
        .is_some_and(|slots| {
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
        })
}

fn find_char(package: &Package, wanted: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "Chars")
        .context("missing building_data.Chars")?;
    ids.sort();
    ids.into_iter()
        .find(|id| owns_buff(package, id, wanted))
        .ok_or_else(|| anyhow::anyhow!("no character owns {wanted}"))
}

fn find_formula(package: &Package, wanted: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "ManufactFormulas")
        .context("missing building_data.ManufactFormulas")?;
    ids.sort();
    ids.into_iter()
        .find(|id| {
            package
                .record("building_data", "ManufactFormulas", id)
                .and_then(|row| row.str("BuffType"))
                == Some(wanted)
        })
        .ok_or_else(|| anyhow::anyhow!("no formula for {wanted}"))
}

fn project(
    package: &Package,
    eliminator: &str,
    cost_operator: &str,
    formula: &str,
    enabled: bool,
) -> Result<[(i64, Option<i64>); 2]> {
    let mut slots = Map::new();
    slots.insert(
        "m0".into(),
        json!({ "roomId": "MANUFACTURE", "level": 3, "state": 2, "charInstIds": [1, 2] }),
    );
    let save = json!({
        "building": {
            "chars": { "1": { "ap": 8_640_000 }, "2": { "ap": 8_640_000 } },
            "roomSlots": slots,
            "rooms": { "MANUFACTURE": { "m0": { "formulaId": formula, "buff": {} } } }
        },
        "troop": { "chars": {
            "1": { "charId": eliminator, "level": 90, "evolvePhase": 2 },
            "2": { "charId": cost_operator, "level": 90, "evolvePhase": 2 }
        } }
    });
    let mut state = PlayerState::from_save_str(&save.to_string())?;
    ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
    if enabled {
        ext::ext_set_i64(
            &mut state,
            &["building", "manufactureSelfCostEliminationFixAt"],
            1,
        )?;
    }
    mood::recompute_char_scales_at(&mut state, Some(package), 1)?;
    Ok([1_i64, 2_i64].map(|inst| {
        let key = inst.to_string();
        (
            state
                .get_i64(&["building", "chars", &key, "changeScale"])
                .unwrap_or(0),
            state.get_i64(&[
                "building",
                "rooms",
                "MANUFACTURE",
                "m0",
                "buff",
                "apCost",
                "self",
                &key,
            ]),
        )
    }))
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into()
    });
    let package = Package::open(path)?;
    let eliminator = find_char(&package, "manu_cost_all[000]")?;
    let cost_operator = find_char(&package, "manu_formula_spd&cost[000]")?;
    let formula = find_formula(&package, "M_GOLD")?;
    println!("eliminator={eliminator} cost_operator={cost_operator} gold_formula={formula}");
    println!("BASELINE {:?}", project(&package, &eliminator, &cost_operator, &formula, false)?);
    println!("MODIFIED {:?}", project(&package, &eliminator, &cost_operator, &formula, true)?);
    println!("ROLLBACK {:?}", project(&package, &eliminator, &cost_operator, &formula, false)?);
    Ok(())
}
