use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_rules::{ext, room_speed};
use dtnext_state::PlayerState;
use serde_json::{json, Map};

fn char_has_buff(package: &Package, char_id: &str, wanted: &str) -> bool {
    let Some(character) = package.record("building_data", "Chars", char_id) else {
        return false;
    };
    let Some(slots) = character.list("BuffChar") else {
        return false;
    };
    (0..slots.len()).any(|slot_index| {
        slots
            .table(slot_index)
            .and_then(|slot| slot.list("BuffData"))
            .is_some_and(|data| {
                (0..data.len()).any(|buff_index| {
                    data.table(buff_index)
                        .and_then(|buff| buff.str("BuffId"))
                        == Some(wanted)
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
        .find(|char_id| char_has_buff(package, char_id, wanted))
        .ok_or_else(|| anyhow::anyhow!("no operator with {wanted}"))
}

fn gold_formula(package: &Package) -> Result<String> {
    let mut ids = package
        .keys("building_data", "ManufactFormulas")
        .context("missing building_data.ManufactFormulas")?;
    ids.sort();
    ids.into_iter()
        .find(|id| {
            package
                .record("building_data", "ManufactFormulas", id)
                .and_then(|row| row.str("BuffType"))
                == Some("M_GOLD")
        })
        .ok_or_else(|| anyhow::anyhow!("no gold formula"))
}

fn state_for(source: &str, target: &str, formula: &str) -> Result<PlayerState> {
    let mut room_slots = Map::new();
    let mut manufacture_rooms = Map::new();
    for index in 0..4 {
        let slot = format!("m{index}");
        room_slots.insert(
            slot.clone(),
            json!({ "roomId": "MANUFACTURE", "level": 3, "state": 2, "charInstIds": [] }),
        );
        manufacture_rooms.insert(
            slot,
            json!({ "formulaId": formula, "buff": {} }),
        );
    }
    room_slots.insert(
        "source".into(),
        json!({ "roomId": "TRADING", "level": 3, "state": 2, "charInstIds": [1] }),
    );
    room_slots.insert(
        "target".into(),
        json!({ "roomId": "TRADING", "level": 3, "state": 2, "charInstIds": [2] }),
    );
    let save = json!({
        "building": {
            "chars": {
                "1": { "ap": 8_640_000 },
                "2": { "ap": 8_640_000 }
            },
            "roomSlots": room_slots,
            "rooms": {
                "MANUFACTURE": manufacture_rooms,
                "TRADING": {
                    "source": { "buff": {}, "stock": [], "stockLimit": 4 },
                    "target": { "buff": {}, "stock": [], "stockLimit": 4 }
                }
            }
        },
        "troop": {
            "chars": {
                "1": { "charId": source, "level": 90, "evolvePhase": 2 },
                "2": { "charId": target, "level": 90, "evolvePhase": 2 }
            }
        }
    });
    PlayerState::from_save_str(&save.to_string()).context("create fixture state")
}

fn project(
    package: &Package,
    source: &str,
    target: &str,
    formula: &str,
    enabled: bool,
) -> Result<(f64, f64)> {
    let mut state = state_for(source, target, formula)?;
    ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
    if enabled {
        room_speed::enable_trade_gold_line_global(&mut state, 1)?;
    }
    room_speed::apply_room_speed_projection(&mut state, Some(package))?;
    let source_speed = state
        .get_f64(&["building", "rooms", "TRADING", "source", "buff", "speed"])
        .unwrap_or(0.0);
    let target_speed = state
        .get_f64(&["building", "rooms", "TRADING", "target", "buff", "speed"])
        .unwrap_or(0.0);
    Ok((source_speed, target_speed))
}

fn main() -> Result<()> {
    let package_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into());
    let package = Package::open(package_path)?;
    let source = find_char(&package, "trade_ord_line_gold[000]")?;
    let target = find_char(&package, "trade_ord_spd&gold[100]")?;
    let formula = gold_formula(&package)?;
    if source == target {
        bail!("provider and consumer fixtures must differ");
    }
    let baseline = project(&package, &source, &target, &formula, false)?;
    let modified = project(&package, &source, &target, &formula, true)?;
    let rollback = project(&package, &source, &target, &formula, false)?;
    println!("BASELINE source={:.4} target={:.4}", baseline.0, baseline.1);
    println!("MODIFIED source={:.4} target={:.4}", modified.0, modified.1);
    println!("ROLLBACK source={:.4} target={:.4}", rollback.0, rollback.1);
    if (modified.0 - baseline.0).abs() > 1e-9 || modified.1 <= baseline.1 {
        bail!("global line transfer must affect other stations but not the source station");
    }
    if (rollback.0 - baseline.0).abs() > 1e-9 || (rollback.1 - baseline.1).abs() > 1e-9 {
        bail!("rollback differs from baseline");
    }
    Ok(())
}
