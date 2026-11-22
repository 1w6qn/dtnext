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

fn find_term_char(package: &Package, term_id: &str) -> Result<String> {
    let names: Vec<String> = package
        .record("gamedata_const", "TermDescriptionDict", term_id)
        .and_then(|row| row.str("Description"))
        .unwrap_or_default()
        .lines()
        .skip(1)
        .flat_map(|line| line.split(['、', '，', ',']))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let mut ids = package
        .keys("character_table", "Characters")
        .context("missing character_table.Characters")?;
    ids.sort();
    ids.into_iter()
        .find(|id| {
            package
                .record("character_table", "Characters", id)
                .and_then(|row| row.str("Name"))
                .is_some_and(|name| names.iter().any(|candidate| candidate == name))
        })
        .ok_or_else(|| anyhow::anyhow!("no character listed in {term_id}"))
}

fn state_for(hire: &str, ash: &str, beverage: &str, ursus: &str) -> Result<PlayerState> {
    let mut room_slots = Map::new();
    room_slots.insert(
        "hire".into(),
        json!({ "roomId": "HIRE", "level": 3, "state": 2, "charInstIds": [1] }),
    );
    room_slots.insert(
        "control".into(),
        json!({ "roomId": "CONTROL", "level": 5, "state": 2, "charInstIds": [2, 3, 4] }),
    );
    let save = json!({
        "building": {
            "chars": {
                "1": { "ap": 8_640_000 },
                "2": { "ap": 8_640_000 },
                "3": { "ap": 8_640_000 },
                "4": { "ap": 8_640_000 }
            },
            "roomSlots": room_slots,
            "rooms": {
                "HIRE": { "hire": { "state": 1, "buff": {} } },
                "CONTROL": { "control": { "buff": {} } }
            }
        },
        "troop": {
            "chars": {
                "1": { "charId": hire, "level": 90, "evolvePhase": 2 },
                "2": { "charId": ash, "level": 90, "evolvePhase": 2 },
                "3": { "charId": beverage, "level": 90, "evolvePhase": 2 },
                "4": { "charId": ursus, "level": 90, "evolvePhase": 2 }
            }
        }
    });
    PlayerState::from_save_str(&save.to_string()).context("create fixture state")
}

fn project(
    package: &Package,
    hire: &str,
    ash: &str,
    beverage: &str,
    ursus: &str,
    modified: bool,
) -> Result<(i64, i64, f64, bool)> {
    let mut state = state_for(hire, ash, beverage, ursus)?;
    if modified {
        room_speed::enable_multi_resource_speed(&mut state, 1)?;
    }
    room_speed::apply_room_speed_projection(&mut state, Some(package))?;
    let pool = dtnext_rules::resource_points::resource_pool_from_state(&mut state, package)?;
    let speed = state
        .get_f64(&["building", "rooms", "HIRE", "hire", "buff", "speed"])
        .unwrap_or(0.0);
    Ok((
        pool.get("bd_ash").copied().unwrap_or(0),
        pool.get("bd_tachanka").copied().unwrap_or(0),
        speed,
        room_speed::multi_resource_speed_enabled(&mut state),
    ))
}

fn main() -> Result<()> {
    let package_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into());
    let package = Package::open(package_path)?;
    let hire = find_char(&package, "hire_spd_blitz[000]")?;
    let ash = find_char(&package, "control_mp_bd[000]")?;
    let beverage = find_char(&package, "control_mp_bd[010]")?;
    let ursus = find_term_char(&package, "cc.g.ussg")?;
    if hire == ash || hire == beverage || hire == ursus || ash == beverage || ash == ursus || beverage == ursus {
        bail!("fixture operators must be distinct");
    }
    let baseline = project(&package, &hire, &ash, &beverage, &ursus, false)?;
    let modified = project(&package, &hire, &ash, &beverage, &ursus, true)?;
    let rollback = project(&package, &hire, &ash, &beverage, &ursus, false)?;
    println!("hire={hire} ash_provider={ash} beverage_provider={beverage} ursus={ursus}");
    println!("BASELINE marker={} pool_ash={} pool_tachanka={} speed={:.4}",
        baseline.3, baseline.0, baseline.1, baseline.2);
    println!("MODIFIED marker={} pool_ash={} pool_tachanka={} speed={:.4}",
        modified.3, modified.0, modified.1, modified.2);
    println!("ROLLBACK marker={} pool_ash={} pool_tachanka={} speed={:.4}",
        rollback.3, rollback.0, rollback.1, rollback.2);
    if baseline.3 || !modified.3 || rollback.3 {
        bail!("version marker states are incorrect");
    }
    if baseline.0 != 2 || baseline.1 != 1 || modified.0 != 2 || modified.1 != 1 {
        bail!("fixture resource pools differ from expected values");
    }
    if (baseline.2 - 0.15).abs() > 1e-9 || (modified.2 - 0.40).abs() > 1e-9 {
        bail!("legacy or multi-resource hire speed differs from expected value");
    }
    if (rollback.2 - baseline.2).abs() > 1e-9 || rollback.3 {
        bail!("rollback differs from baseline");
    }
    Ok(())
}
