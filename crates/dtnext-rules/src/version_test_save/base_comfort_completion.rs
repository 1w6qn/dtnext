use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{construction::{room_type_flag, BUILDING_TABLE}, diy, load_furniture_index, RuleError};

const ROOMS: usize = 4;
const FURNITURE_TYPE: &str = "enum__Torappu_BuildingData_FurnitureType";

/// Fit only whole authored QuickSetup layouts. The preset is the provenance
/// for its placement geometry; do not compose, rotate, or reposition items.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let missing = |what| RuleError::internal(format!("Maxed dormitory template: {what}"));
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")
        .ok_or_else(|| missing("missing building content"))?;
    let custom = root.table("CustomData").ok_or_else(|| missing("missing furniture content"))?;
    let themes = custom.list("Themes").ok_or_else(|| missing("missing authored themes"))?;
    let rows = custom.list("Furnitures").ok_or_else(|| missing("missing furniture definitions"))?;
    let phases = root.table("DormData").and_then(|v|v.list("Phases"))
        .ok_or_else(||missing("missing dormitory phase limits"))?;
    let duplicate = root.i64("FurniDuplicationLimit").filter(|v|*v>0)
        .ok_or_else(||missing("missing same-version scoring limit"))?;
    let room_type = room_type_flag("DORMITORY").ok_or_else(||missing("room type"))?;
    let mut defs = BTreeMap::new();
    for i in 0..rows.len() {
        if let Some((id,row))=rows.table(i).and_then(|kv|Some((kv.str("Key")?,kv.table("Value")?))) {
            defs.insert(id,row);
        }
    }
    let mut draft=state.fork();
    let slots = draft.get(&["building","roomSlots"]).ok_or_else(|| missing("missing completed slots"))?;
    let mut dorms = Vec::new();
    for (slot, room) in slots.as_object().into_iter().flatten() {
        if room["roomId"]!="DORMITORY" { continue; }
        if room["state"]!=2 { return Err(missing("unbuilt dormitory")); }
        let phase=room["level"].as_i64().and_then(|v|usize::try_from(v-1).ok())
            .ok_or_else(||missing("invalid dormitory level"))?;
        let cap=phases.table(phase).and_then(|row|row.i64("DecorationLimit"))
            .filter(|v|*v>0).ok_or_else(||missing("unknown dormitory comfort cap"))?;
        // This generator only decorates empty dormitories.
        if draft.contains(&["building","rooms","DORMITORY",slot,"diySolution"]) {
            return Err(missing("unexpected pre-existing dormitory furniture"));
        }
        dorms.push((slot.as_str(),cap));
    }
    dorms.sort_unstable();
    if dorms.len()!=ROOMS { return Err(missing("four dormitories required")); }

    let index=load_furniture_index(package);
    let mut candidates=Vec::new();
    for i in 0..themes.len() {
        let Some((id, theme))=themes.table(i).and_then(|kv|Some((kv.str("Key")?,kv.table("Value")?))) else { continue };
        if theme.i64("EnableRoomType").is_none_or(|mask|mask&room_type==0) { continue; }
        let Some((solution,counts))=native_layout(package,&theme,&defs,room_type) else { continue; };
        let value=counts.iter().fold(index.room_group_comfort(&counts), |value,(item,copies)|
            value.saturating_add(index.comfort(item).saturating_mul((*copies).min(duplicate))));
        if dorms.iter().all(|(_,cap)|value>=*cap) { candidates.push((id,solution,counts)); }
    }
    candidates.sort_by_key(|(id,_,_)|*id);
    for (slot,cap) in dorms {
        let mut placed=false;
        for (_,solution,counts) in &candidates {
            if counts.iter().any(|(id,count)| {
                let owned=draft.get_i64(&["building","furniture",id,"count"]).unwrap_or(0);
                let used=draft.get_i64(&["building","furniture",id,"inUse"]).unwrap_or(0);
                *count>owned.saturating_sub(used)
            }) { continue; }
            let outcome=diy::change_diy_solution_at(&mut draft,&index,slot,solution,Some(package),now)
                .map_err(|error|RuleError::internal(error.to_string()))?;
            if outcome.applied {
                if outcome.comfort!=cap { return Err(missing("ordinary score disagrees with the authored preset")); }
                placed=true;
                break;
            }
        }
        if !placed { return Err(missing("no additional complete authored theme fits available furniture")); }
    }
    *state=draft;
    Ok(())
}

fn native_layout(
    package: &Package, theme: &Record<'_>, defs: &BTreeMap<&str,Record<'_>>, room_type: i64,
) -> Option<(Value,BTreeMap<String,i64>)> {
    let items=theme.list("QuickSetup")?;
    let mut wall=None;
    let mut floor=None;
    let mut carpet=Vec::new();
    let mut other=Vec::new();
    let mut counts=BTreeMap::<String,i64>::new();
    for i in 0..items.len() {
        let item=items.table(i)?;
        let id=item.str("FurnitureId").filter(|id|!id.is_empty())?;
        let def=defs.get(id)?;
        if def.i64("EnableRoomType").is_some_and(|mask|mask>0 && mask&room_type==0) { return None; }
        *counts.entry(id.to_owned()).or_default()+=1;
        let kind=package.enum_name(FURNITURE_TYPE,def.i64("Type").unwrap_or(0))?;
        match kind {
            "WALLPAPER" if wall.is_none() => wall=Some(id),
            "FLOOR" if floor.is_none() => floor=Some(id),
            "WALLPAPER" | "FLOOR" => return None,
            kind => {
                // Native 2.8.01 FurnitureQuickSetupItemAdapter getters return
                // these fields directly (Pos0 -> x, Pos1 -> y, Dir -> dir).
                // FlatBuffers authors omit scalar zero defaults.
                let piece=json!({"id":id,"coordinate":{
                    "x":item.i64("Pos0").unwrap_or(0),"y":item.i64("Pos1").unwrap_or(0),
                    "dir":item.i64("Dir").unwrap_or(0)}});
                if kind=="CARPET" { carpet.push(piece); } else { other.push(piece); }
            }
        }
    }
    Some((json!({"wallPaper":wall?,"floor":floor?,"carpet":carpet,"other":other}),counts))
}
