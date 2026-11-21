use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_rules::{ext, mood};
use dtnext_state::PlayerState;
use serde_json::json;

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

fn find_char(package: &Package, wanted: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "Chars")
        .context("missing building_data.Chars")?;
    ids.sort();
    ids.into_iter()
        .find(|id| has_buff(package, id, wanted))
        .ok_or_else(|| anyhow::anyhow!("no character owns {wanted}"))
}

fn find_other_char(package: &Package, excluded: &str) -> Result<String> {
    let mut ids = package
        .keys("building_data", "Chars")
        .context("missing building_data.Chars")?;
    ids.sort();
    ids.into_iter()
        .find(|id| id != excluded)
        .ok_or_else(|| anyhow::anyhow!("no second building character"))
}

fn run(
    package: &Package,
    owner: &str,
    trainee: &str,
    marker: bool,
    training: bool,
) -> Result<f64> {
    let trainee_state = if training { 1 } else { 0 };
    let save = json!({
        "building": {
            "chars": {
                "1": {"ap": 8_640_000},
                "2": {"ap": 8_640_000}
            },
            "roomSlots": {
                "c0": {"roomId": "CONTROL", "level": 3, "state": 2, "charInstIds": [1]},
                "t0": {"roomId": "TRAINING", "level": 3, "state": 2, "charInstIds": [2]}
            },
            "rooms": {
                "CONTROL": {"c0": {"buff": {}}},
                "TRAINING": {
                    "t0": {
                        "buff": {},
                        "trainee": {
                            "state": trainee_state,
                            "charInstId": if training { 2 } else { 0 },
                            "targetSkill": if training { 0 } else { -1 },
                            "speed": 1.0
                        }
                    }
                }
            }
        },
        "troop": {
            "chars": {
                "1": {"charId": owner, "level": 90, "evolvePhase": 2},
                "2": {"charId": trainee, "level": 90, "evolvePhase": 2}
            }
        }
    });
    let mut state = PlayerState::from_save_str(&save.to_string())?;
    ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
    if marker {
        ext::ext_set_i64(&mut state, &["building", "controlTrainingScopeSince"], 1)?;
    }
    let projection = mood::recompute_control_projection(&mut state, package)?;
    Ok(projection.training_speed)
}

fn main() -> Result<()> {
    let package_path = std::env::args().nth(1).unwrap_or_else(|| {
        "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into()
    });
    let package = Package::open(package_path)?;
    let owner = find_char(&package, "control_train_spd[010]")?;
    let trainee = find_other_char(&package, &owner)?;

    let baseline_idle = run(&package, &owner, &trainee, false, false)?;
    let baseline_training = run(&package, &owner, &trainee, false, true)?;
    let modified_idle = run(&package, &owner, &trainee, true, false)?;
    let modified_training = run(&package, &owner, &trainee, true, true)?;
    let rollback_idle = run(&package, &owner, &trainee, false, false)?;

    println!("operator={owner} trainee={trainee}");
    println!("BASELINE idle={baseline_idle:.4} training={baseline_training:.4}");
    println!("MODIFIED idle={modified_idle:.4} training={modified_training:.4}");
    println!("ROLLBACK idle={rollback_idle:.4}");

    if (baseline_idle - 0.05).abs() > 1e-9
        || (baseline_training - 0.05).abs() > 1e-9
        || modified_idle.abs() > 1e-9
        || (modified_training - 0.05).abs() > 1e-9
        || (rollback_idle - baseline_idle).abs() > 1e-9
    {
        bail!("control training scope behavior mismatch");
    }
    Ok(())
}
