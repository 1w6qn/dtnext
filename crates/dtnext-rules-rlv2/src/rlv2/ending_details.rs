//! Original-package narrative details belong to the accepted run, not to an
//! encounter menu. These receipts are private. Only separately verified wire
//! fields may be copied into the client report.
use super::{content::RogueTables, BattleOutcome};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const ROOT: &[&str] = &["rlv2", "run", "endingDetails"];

#[derive(Deserialize, Serialize)]
pub(super) struct ObservedBattle {
    pub(super) stage: String,
    pub(super) ending: Option<String>,
    pub(super) victory: bool,
    /// An absent raw target-life counter is not evidence for zero loss.
    pub(super) life_lost: Option<i64>,
    pub(super) life_left: Option<i64>,
    pub(super) healing_milli: Option<i64>,
    pub(super) enemy_kills: BTreeMap<String, i64>,
    pub(super) enemy_exits: BTreeMap<String, i64>,
    pub(super) deployments: BTreeMap<String, i64>,
    pub(super) squad: Vec<Value>,
}

/// Store verified private facts beside (never inside) the existing wire battle.
pub(super) fn note_battle(
    state: &mut PlayerState, index: usize, battle: &Value, outcome: &BattleOutcome,
    ending: Option<&str>,
) -> RuleResult {
    let theme = super::common::current_theme(state);
    let castle = theme.as_deref() == Some("rogue_1");
    if !castle && !(matches!(theme.as_deref(), Some("rogue_3" | "rogue_4")) && ending.is_some()) {
        return Ok(());
    }
    let key = index.to_string();
    let path = ["rlv2", "run", "steps", key.as_str(), "archiveBattle"];
    let stage = battle["stage"].as_str().filter(|id| !id.is_empty());
    if let Some(stage) = stage.filter(|_| outcome.played_out()) {
        let proof = ObservedBattle {
            stage: stage.to_owned(),
            ending: ending.map(str::to_owned),
            victory: battle["state"].as_i64() == Some(3),
            life_lost: outcome.hp_left.and_then(|_| battle["costHP"].as_i64()).filter(|&n| n >= 0),
            life_left: outcome.hp_left.and_then(|_| battle["leastHP"].as_i64()).filter(|&n| n >= 0),
            healing_milli: outcome.total_heal_milli,
            enemy_kills: if castle { outcome.enemy_kills.clone() } else { BTreeMap::new() },
            enemy_exits: outcome.enemy_exits.clone(),
            deployments: if castle { outcome.deployments.clone() } else { BTreeMap::new() },
            squad: if castle { battle["squadChars"].as_array().cloned().unwrap_or_default() } else { Vec::new() },
        };
        crate::ext::ext_write(state, &path, &proof)?;
    } else {
        crate::ext::ext_remove(state, &path)?;
    }
    Ok(())
}

pub(super) fn observed_battles(state: &mut PlayerState) -> Vec<ObservedBattle> {
    crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default().object_values()
        .filter_map(|row| row.get("archiveBattle"))
        .filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect()
}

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
    state: &mut PlayerState, pkg: &Package, current: &Value, scene_id: &str, choice_id: &str, now: i64,
) -> RuleResult {
    let Some(index) = current_step(current) else { return Ok(()); };
    let Some(theme) = current["game"]["theme"].as_str() else { return Ok(()); };
    let Some(detail) = pkg.rogue_detail(theme) else { return Ok(()); };
    if detail.dict_record("ChoiceScenes", scene_id).is_none()
        || detail.dict_record("Choices", choice_id).is_none()
    { return Ok(()); }
    super::endbook::note_scene_entered(state, pkg, theme, &detail, scene_id, now)?;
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

/// A Mini Theater insertion is one accepted option that actually debited
/// gold. The two-ingot price is not two insertions, and refunds do not count.
pub(in crate::rlv2) fn note_paid_choice(
    state: &mut PlayerState, pkg: &Package, current: &Value, scene_id: &str, choice_id: &str,
    paid_gold: i64,
) -> RuleResult {
    if paid_gold <= 0 || current["game"]["theme"].as_str() != Some("rogue_1") { return Ok(()); }
    let (Some(index), Some(detail)) = (current_step(current), pkg.rogue_detail("rogue_1")) else { return Ok(()); };
    let scene = detail.dict_record("ChoiceScenes", scene_id);
    let choice = detail.dict_record("Choices", choice_id);
    if scene.and_then(|row| row.str("Title")) != Some("微型舞台")
        || choice.and_then(|row| row.str("Title")) != Some("投入硬币")
        || choice.and_then(|row| row.str("Description")) != Some("消耗<@ro.lose>2</>源石锭")
    { return Ok(()); }
    let key = index.to_string();
    let path = &[ROOT, &["coin", &key]].concat();
    let old = crate::ext::ext_get_i64(state, path).unwrap_or(0);
    crate::ext::ext_set_i64(state, path, old.saturating_add(1)).map(|_| ())
}

pub(super) fn coin_insertions(state: &mut PlayerState) -> RuleResult<(i64, i64)> {
    let rows = crate::ext::ext_read::<BTreeMap<String, i64>>(state, &[ROOT, &["coin"]].concat())?
        .unwrap_or_default();
    Ok(rows.into_values().fold((0_i64, 0_i64), |(total, max), value| {
        (total.saturating_add(value), max.max(value))
    }))
}

pub(super) fn purchase_spent(state: &mut PlayerState, currency: &str) -> RuleResult<i64> {
    let rows = crate::ext::ext_read::<BTreeMap<String, Vec<Purchase>>>(state, &[ROOT, &["purchase"]].concat())?
        .unwrap_or_default();
    Ok(rows.into_values().flatten().filter(|row| row.currency == currency && row.paid > 0)
        .map(|row| row.paid).fold(0, i64::saturating_add))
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
