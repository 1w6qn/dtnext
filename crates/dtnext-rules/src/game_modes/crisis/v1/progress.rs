use dtnext_rules_core::prelude::*;

use super::super::empty_shop;
use super::ensure_obj_child;
use crate::game_modes::progress::write;

pub(super) fn read(state: &mut PlayerState, season_id: &str, collect_boxes: bool) -> Value {
    let mut map = Map::new();
    for key in ["current", "lst", "nst", "map", "shop", "box", "training"] {
        if let Some(value) = state.get(&["crisis", key]) {
            map.insert(key.into(), value);
        }
    }
    if let Some(seasons) = state.object_row(&["crisis", "season"]) {
        let selected = if !seasons.is_object() {
            seasons.to_value()
        } else if collect_boxes {
            // 补发物资按原存档顺序入箱，零余额的往期赛季无需展开。
            seasons
                .entries()
                .filter(|(id, row)| *id == season_id || row.get_i64_or_zero("tCoin") > 0)
                .map(|(id, row)| (id.to_owned(), row.to_value()))
                .collect()
        } else {
            let mut selected = Map::new();
            if let Some(value) = seasons.get_value(season_id) {
                selected.insert(season_id.to_owned(), value);
            }
            Value::Object(selected)
        };
        map.insert("season".into(), selected);
    }
    map.entry("current").or_insert_with(|| json!(""));
    map.entry("lst").or_insert_with(|| json!(0));
    map.entry("nst").or_insert_with(|| json!(0));
    map.entry("map").or_insert_with(|| json!({}));
    map.entry("shop").or_insert_with(empty_shop);
    map.entry("season").or_insert_with(|| json!({}));
    map.entry("box").or_insert_with(|| json!([]));
    map.entry("training")
        .or_insert_with(|| json!({ "nst": 0, "currentStage": [], "stage": {} }));
    Value::Object(map)
}

pub(super) fn store(state: &mut PlayerState, root: &Value) -> RuleResult<bool> {
    let mut changed = false;
    for (key, value) in root.object_entries() {
        if key == "season" && value.is_object() && state.object_len(&["crisis", key]).is_some() {
            for (id, season) in value.object_entries() {
                changed |= write(state, &["crisis", key, id], season)?;
            }
        } else {
            changed |= write(state, &["crisis", key], value)?;
        }
    }
    Ok(changed)
}

pub(super) fn ensure_season<'a>(root: &'a mut Value, season_id: &str) -> &'a mut Value {
    let season = ensure_obj_child(ensure_obj_child(root, "season"), season_id);
    let map = season.as_object_mut().expect("season");
    map.entry("coin").or_insert_with(|| json!(0));
    map.entry("tCoin").or_insert_with(|| json!(0));
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("sInfo").or_insert_with(|| json!({}));
    let perm = ensure_obj_child(season, "permanent");
    let permanent = perm.as_object_mut().expect("permanent");
    permanent.entry("nst").or_insert_with(|| json!(-1));
    permanent.entry("rune").or_insert_with(|| json!({}));
    permanent.entry("point").or_insert_with(|| json!(-1));
    permanent.entry("challenge").or_insert_with(|| json!({}));
    let challenge = ensure_obj_child(perm, "challenge");
    let challenge = challenge.as_object_mut().expect("challenge");
    challenge.entry("taskList").or_insert_with(|| json!({}));
    challenge.entry("topPoint").or_insert_with(|| json!(-1));
    challenge.entry("pointList").or_insert_with(|| json!({}));
    season
}
