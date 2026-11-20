use anyhow::{Context, Result};
use dtnext_data::Package;
use dtnext_rules::{mood, recycle};
use dtnext_state::PlayerState;
use serde_json::json;

fn recycle_staff(package: &Package) -> Result<String> {
    let mut chars = package
        .keys("building_data", "Chars")
        .context("missing building_data.Chars")?;
    chars.sort();
    for char_id in chars {
        let Some(character) = package.record("building_data", "Chars", &char_id) else {
            continue;
        };
        let Some(slots) = character.list("BuffChar") else {
            continue;
        };
        for slot_index in 0..slots.len() {
            let Some(slot) = slots.table(slot_index) else {
                continue;
            };
            let Some(data) = slot.list("BuffData") else {
                continue;
            };
            for buff_index in 0..data.len() {
                let Some(buff) = data.table(buff_index) else {
                    continue;
                };
                if matches!(buff.str("BuffId"), Some("recycle_spd&cost[100]" | "recycle_spd&cost[110]")) {
                    return Ok(char_id);
                }
            }
        }
    }
    anyhow::bail!("no recycle_spd&cost[100]/[110] staff in package")
}

fn state_for(char_id: &str) -> Result<PlayerState> {
    let save = json!({
        "building": {
            "chars": { "1": { "ap": 8_640_000 } },
            "roomSlots": {
                "slot_0": { "roomId": "RECYCLE", "state": 2, "level": 3, "charInstIds": [1] }
            },
            "rooms": { "RECYCLE": { "slot_0": { "buff": {} } } }
        },
        "troop": {
            "chars": { "1": { "charId": char_id, "level": 90, "evolvePhase": 2 } }
        }
    });
    PlayerState::from_save_str(&save.to_string()).context("create fixture state")
}

fn report(label: &str, package: &Package, char_id: &str, enable: bool) -> Result<()> {
    let mut state = state_for(char_id)?;
    if enable {
        recycle::enable_mood_cost_projection(&mut state, 1)?;
    }
    let changed = mood::apply_room_ap_cost_projection(&mut state, package)?;
    let value = state.get_i64(&[
        "building",
        "rooms",
        "RECYCLE",
        "slot_0",
        "buff",
        "apCost",
        "self",
        "1",
    ]);
    println!("{label} marker={} changed={changed} value={}",
        recycle::mood_cost_projection_enabled(&mut state),
        value.map_or_else(|| "none".to_string(), |value| value.to_string()));
    Ok(())
}

fn main() -> Result<()> {
    let package_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".into());
    let package = Package::open(package_path)?;
    let char_id = recycle_staff(&package)?;
    report("BASELINE", &package, &char_id, false)?;
    report("MODIFIED", &package, &char_id, true)?;
    report("ROLLBACK", &package, &char_id, false)?;
    Ok(())
}
