use dtnext_data::Package;
use dtnext_rules::{ext, mood, resource_points};
use dtnext_state::PlayerState;
use serde_json::{json, Map};
use std::collections::HashMap;

fn run(package: &Package, include_activity: bool, scoped: bool) -> anyhow::Result<(i64, i64)> {
    let mut slots_map = Map::new();
    slots_map.insert("m0".into(), json!({"roomId":"MANUFACTURE","level":3,"state":2,"charInstIds":[1]}));
    slots_map.insert("d0".into(), json!({"roomId":"DORMITORY","level":1,"state":2,"charInstIds":[]}));
    slots_map.insert("p0".into(), json!({"roomId":"PRIVATE","level":8,"state":2,"charInstIds":[]}));
    let save = json!({"building":{"chars":{"1":{"ap":8640000}},"roomSlots":slots_map,"rooms":{"MANUFACTURE":{"m0":{"buff":{}}}}},"troop":{"chars":{"1":{"charId":"char_4054_malist","level":90,"evolvePhase":2}}}});
    let mut state = PlayerState::from_save_str(&save.to_string())?;
    if include_activity {
        state.set_value(&["building","roomSlots","p0","charInstIds"],json!([2]))?;
        state.set_value(&["building","chars","2"],json!({"ap":8640000}))?;
        state.set_value(&["troop","chars","2"],json!({"charId":"char_4054_malist","level":90,"evolvePhase":2}))?;
    }
    if scoped {
        ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 1)?;
        ext::ext_set_i64(&mut state, &["building", "facilityLevelScopeSince"], 1)?;
    }
    let active: HashMap<i64, Vec<mood::ActiveBuff>> = (1_i64..=if include_activity { 2 } else { 1 })
        .map(|inst| (inst, mood::active_buffs(package, "char_4054_malist", 90, 2, if inst == 1 {"MANUFACTURE"} else {"PRIVATE"}, false)))
        .collect();
    let slots = vec![
        ("m0".into(), "MANUFACTURE".into(), 3, vec![1]),
        ("d0".into(), "DORMITORY".into(), 1, Vec::new()),
        ("p0".into(), "PRIVATE".into(), 8, if include_activity { vec![2] } else { Vec::new() }),
    ];
    let marker = ext::ext_get_i64(&mut state, &["building", "facilityLevelScopeSince"]).is_some();
    println!("SCOPE_MARKER={marker}");
    let cold = resource_points::resource_pool_from_state(&mut state, package)?
        .get("bd_malist")
        .copied()
        .unwrap_or(0);
    let active_pool = resource_points::resource_pool_from_active(
        &mut state,
        &slots,
        &active,
        Some(package),
    )?
    .get("bd_malist")
    .copied()
    .unwrap_or(0);
    Ok((cold, active_pool))
}
fn main()->anyhow::Result<()> {
    let p=Package::open("data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793")?;
    let base=run(&p,false,false)?; let with_activity=run(&p,true,false)?;
    let scoped=run(&p,false,true)?; let rollback=run(&p,false,false)?;
    println!("BASELINE private_level=8 activity_workers=0 cold={} active={}",base.0,base.1);
    println!("COUNTERFACTUAL private_level=8 activity_workers=1 cold={} active={}",with_activity.0,with_activity.1);
    println!("MODIFIED private_level=8 activity_workers=0 cold={} active={}",scoped.0,scoped.1);
    println!("ROLLBACK private_level=8 activity_workers=0 cold={} active={}",rollback.0,rollback.1);
    Ok(())
}
