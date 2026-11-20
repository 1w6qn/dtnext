use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_rules::room_speed;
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

fn state_for(char_id: &str, formula: &str) -> Result<PlayerState> {
    let mut room_slots = Map::new();
    room_slots.insert(
        "m0".into(),
        json!({ "roomId": "MANUFACTURE", "level": 3, "state": 2, "charInstIds": [1] }),
    );
    let mut trading_rooms = Map::new();
    for index in 0..3 {
        let slot = format!("t{index}");
        room_slots.insert(
            slot.clone(),
            json!({ "roomId": "TRADING", "level": 3, "state": 2, "charInstIds": [] }),
        );
        trading_rooms.insert(slot, json!({ "buff": {}, "stock": [], "stockLimit": 4 }));
    }
    let save = json!({
        "building": {
            "chars": { "1": { "ap": 8_640_000 } },
            "roomSlots": room_slots,
            "rooms": {
                "MANUFACTURE": { "m0": { "formulaId": formula, "buff": {} } },
                "TRADING": trading_rooms
            }
        },
        "troop": {
            "chars": { "1": { "charId": char_id, "level": 90, "evolvePhase": 2 } }
        }
    });
    PlayerState::from_save_str(&save.to_string()).context("create fixture state")
}

fn project(
    package: &Package,
    char_id: &str,
    formula: &str,
    enabled: bool,
) -> Result<(f64, bool)> {
    let mut state = state_for(char_id, formula)?;
    dtnext_rules::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
    if enabled {
        room_speed::enable_manufacture_trade_gold_scope(&mut state, 1)?;
    }
    room_speed::apply_room_speed_projection(&mut state, Some(package))?;
    let speed = state
        .get_f64(&[
            "building",
            "rooms",
            "MANUFACTURE",
            "m0",
            "buff",
            "speed",
        ])
        .unwrap_or(0.0);
    Ok((speed, room_speed::manufacture_trade_gold_scope_enabled(&mut state)))
}

fn main() -> Result<()> {
    let package_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into());
    let package = Package::open(package_path)?;
    let char_id = find_char(&package, "manu_prod_spd&trade[000]")?;
    let gold = find_formula(&package, "M_GOLD")?;
    let exp = find_formula(&package, "M_EXP")?;
    let baseline_gold = project(&package, &char_id, &gold, false)?;
    let modified_gold = project(&package, &char_id, &gold, true)?;
    let baseline_exp = project(&package, &char_id, &exp, false)?;
    let modified_exp = project(&package, &char_id, &exp, true)?;
    let rollback_exp = project(&package, &char_id, &exp, false)?;
    println!("operator={char_id} trading_stations=3 gold_formula={gold} exp_formula={exp}");
    println!("BASELINE gold={:.4} exp={:.4}", baseline_gold.0, baseline_exp.0);
    println!("MODIFIED gold={:.4} marker={} exp={:.4} marker={}",
        modified_gold.0, modified_gold.1, modified_exp.0, modified_exp.1);
    println!("ROLLBACK exp={:.4} marker={}", rollback_exp.0, rollback_exp.1);
    if (baseline_gold.0 - modified_gold.0).abs() > 1e-9 {
        bail!("gold recipe speed changed unexpectedly");
    }
    if (baseline_exp.0 - modified_exp.0 - 0.60).abs() > 1e-9 {
        bail!("non-gold recipe did not lose the three-station +60% effect");
    }
    if (rollback_exp.0 - baseline_exp.0).abs() > 1e-9 || rollback_exp.1 {
        bail!("rollback differs from baseline");
    }
    Ok(())
}
