//! Original-package narrative details belong to the accepted run, not to an
//! encounter menu. These receipts are private. Only separately verified wire
//! fields may be copied into the client report.
use super::content::RogueTables;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const ROOT: &[&str] = &["rlv2", "run", "endingDetails"];

#[derive(Deserialize, Serialize)]
struct SceneChoice {
    scene: String,
    choice: String,
    authored_details: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Purchase {
    id: String,
    count: i64,
    currency: String,
    paid: i64,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Region {
    source: Option<String>,
    destination: String,
}

fn current_step(current: &Value) -> Option<usize> {
    let cursor = &current["player"]["cursor"];
    let zone = cursor["zone"].as_i64().filter(|&n| n > 0)?;
    let place = cursor["position"].as_object()?;
    current["player"]["trace"].as_array()?.iter().rposition(|step| {
        step["zone"].as_i64() == Some(zone) && step["position"].as_object() == Some(place)
    })
}

fn append<T>(state: &mut PlayerState, path: &[&str], fact: T) -> RuleResult
where T: Serialize + serde::de::DeserializeOwned {
    let mut facts = crate::ext::ext_read::<Vec<T>>(state, path)?.unwrap_or_default();
    facts.push(fact);
    crate::ext::ext_write(state, path, &facts).map(|_| ())
}

pub(in crate::rlv2) fn note_scene_choice(
    state: &mut PlayerState, pkg: &Package, current: &Value, scene_id: &str, choice_id: &str,
) -> RuleResult {
    let Some(index) = current_step(current) else { return Ok(()); };
    let Some(detail) = current["game"]["theme"].as_str().and_then(|id| pkg.rogue_detail(id)) else { return Ok(()); };
    if detail.dict_record("ChoiceScenes", scene_id).is_none()
        || detail.dict_record("Choices", choice_id).is_none()
    { return Ok(()); }
    let authored_details = detail.records("EndingDetailList").filter_map(|row| {
        if row.str("ChoiceSceneId") != Some(scene_id) { return None; }
        let params = row.list("ParamList")?;
        // A verified choice or the begin of its dice event does not prove
        // the outcome of an authored result/threshold row.
        if !(0..params.len()).any(|i| params.str(i) == Some(choice_id)) { return None; }
        row.nonempty_str("TextId").map(str::to_owned)
    }).collect();
    append(state, &[ROOT, &["choice", &index.to_string()]].concat(), SceneChoice {
        scene: scene_id.to_owned(),
        choice: choice_id.to_owned(),
        authored_details,
    })
}

pub(in crate::rlv2) fn note_purchase(
    state: &mut PlayerState, pkg: &Package, current: &Value, item_id: &str,
    count: i64, price_id: &str, paid: i64,
) -> RuleResult {
    let Some(index) = current_step(current) else { return Ok(()); };
    if current["game"]["theme"].as_str().and_then(|id| pkg.rogue_detail(id)).is_none()
        || item_id.is_empty() || count <= 0 || paid < 0
    { return Ok(()); }
    append(state, &[ROOT, &["purchase", &index.to_string()]].concat(), Purchase {
        id: item_id.to_owned(), count, currency: price_id.to_owned(), paid,
    })
}

pub(in crate::rlv2) fn note_region(
    state: &mut PlayerState, pkg: &Package, current: &Value, source: Option<i64>, destination: i64,
) -> RuleResult {
    let Some(detail) = current["game"]["theme"].as_str().and_then(|id| pkg.rogue_detail(id)) else { return Ok(()); };
    let zone = |index: i64| {
        let id = current["map"]["zones"][index.to_string()]["id"].as_str()?;
        detail.dict_record("Zones", id).is_some().then_some(id)
    };
    let Some(destination) = zone(destination) else { return Ok(()); };
    let source = source.and_then(zone);
    if source == Some(destination) { return Ok(()); }
    let path = &[ROOT, &["region"]].concat();
    let mut facts = crate::ext::ext_read::<Vec<Region>>(state, path)?.unwrap_or_default();
    let next = Region { source: source.map(str::to_owned), destination: destination.to_owned() };
    if facts.last() == Some(&next) { return Ok(()); }
    facts.push(next);
    crate::ext::ext_write(state, path, &facts).map(|_| ())
}

/// Committed visits are deduplicated by node and scene: five choices in the
/// same encounter are not five visits. Kept distinct from text-matcher hits.
pub(super) fn visited_scenes(
    state: &mut PlayerState, detail: &Record<'_>,
) -> RuleResult<BTreeMap<String, i64>> {
    let steps = crate::ext::ext_read::<BTreeMap<String, Vec<SceneChoice>>>(state, &[ROOT, &["choice"]].concat())?
        .unwrap_or_default();
    let mut counts = BTreeMap::<String, i64>::new();
    for facts in steps.into_values() {
        let titles = facts.into_iter().filter_map(|row| {
            detail.dict_record("ChoiceScenes", &row.scene)?.nonempty_str("Title")
        }).collect::<BTreeSet<_>>();
        for title in titles {
            let count = counts.entry(title.to_owned()).or_default();
            *count = count.saturating_add(1);
        }
    }
    Ok(counts)
}

pub(super) fn passed_regions(state: &mut PlayerState) -> RuleResult<BTreeSet<String>> {
    let rows = crate::ext::ext_read::<Vec<Region>>(state, &[ROOT, &["region"]].concat())?
        .unwrap_or_default();
    Ok(rows.into_iter().filter_map(|row| row.source).collect())
}

/// The regular report counts actual purchases, not quote previews or quantity
/// within a stock slot. Old in-progress games can still have the legacy counter.
pub(super) fn purchase_count(state: &mut PlayerState) -> RuleResult<i64> {
    let steps = crate::ext::ext_read::<BTreeMap<String, Vec<Purchase>>>(state, &[ROOT, &["purchase"]].concat())?
        .unwrap_or_default();
    Ok(steps.into_values().map(|facts| facts.len() as i64).fold(0, i64::saturating_add))
}
