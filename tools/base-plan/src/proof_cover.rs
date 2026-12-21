//! Exact prefix and next-digit range covers. The manifest contains only work requests, never
//! certificates or cursor flags. Every cell is replayed from its root.
use crate::{Options, planner, proof};
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(rename = "cursorVersion")]
    cursor_version: Option<u32>,
    prefixes: Option<Vec<Vec<usize>>>,
    cells: Option<Vec<proof::RootCell>>,
}

impl Manifest {
    fn matches_cursor(&self, cursor_version: u32) -> bool {
        self.cursor_version.unwrap_or(4) == cursor_version
    }
}

fn validate_cover(radices: &[usize], cells: &[proof::RootCell]) -> Result<()> {
    ensure!(!cells.is_empty(), "empty proof cover");
    let mut ordered = cells.iter().map(|cell| cell.compile(radices)).collect::<Result<Vec<_>>>()?;
    ordered.sort_unstable_by(|a, b| a.lower.cmp(&b.lower));
    let mut expected = Some(vec![0; radices.len()]);
    for interval in ordered {
        let next = expected.context("proof cells overlap the end of the canonical frame")?;
        ensure!(interval.lower >= next, "proof cells overlap");
        ensure!(interval.lower == next, "proof cover leaves a gap");
        expected = interval.upper;
    }
    ensure!(expected.is_none(), "proof cover leaves a trailing gap");
    Ok(())
}

fn project_root_cover(cells: &[proof::RootCell]) -> Vec<proof::RootCell> {
    let mut parents = BTreeSet::new();
    cells.iter().filter_map(|cell| {
        if cell.tail.is_none() { return Some(cell.clone()); }
        parents.insert(&cell.prefix).then(|| proof::RootCell {
            prefix: cell.prefix.clone(),
            next_digit: cell.next_digit,
            tail: None,
        })
    }).collect()
}

#[derive(Default)]
struct VerifiedTails {
    groups: BTreeMap<Vec<usize>, (Vec<usize>, Vec<proof::RootCell>)>,
}

impl VerifiedTails {
    fn record(&mut self, scope: &proof::RootCell, child_radices: Option<Vec<usize>>) -> Result<()> {
        if let Some(tail) = &scope.tail {
            let shape = child_radices.context("the nested cell did not independently produce its terminal frame")?;
            tail.compile(&shape)?;
            let (known, cells) = self.groups.entry(scope.prefix.clone())
                .or_insert_with(|| (shape.clone(), Vec::new()));
            ensure!(known == &shape, "terminal frame changed under the same first vector");
            cells.push(tail.as_ref().clone());
        }
        Ok(())
    }

    fn verify(self) -> Result<usize> {
        let count = self.groups.len();
        for (_, (radices, cells)) in self.groups {
            validate_cover(&radices, &cells).context("incomplete or overlapping terminal frame cover")?;
        }
        Ok(count)
    }
}

#[derive(Clone, Copy)]
enum ManifestUse {
    Worklist,
    FullCover,
}

impl ManifestUse {
    fn limits(self) -> (u64, usize) {
        match self {
            Self::Worklist => (1 << 20, 4096),
            Self::FullCover => (16 << 20, 65_536),
        }
    }
}

fn load_cells(path: &Path, cursor_version: u32, use_for: ManifestUse) -> Result<Vec<proof::RootCell>> {
    let (max_bytes, _) = use_for.limits();
    let mut bytes = std::io::Read::take(
        std::fs::File::open(path).context("open proof cover")?,
        max_bytes + 1,
    );
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut bytes, &mut data)?;
    parse_cells(&data, cursor_version, use_for)
}

fn parse_cells(data: &[u8], cursor_version: u32, use_for: ManifestUse) -> Result<Vec<proof::RootCell>> {
    let (max_bytes, max_cells) = use_for.limits();
    ensure!(data.len() as u64 <= max_bytes, "proof manifest exceeds {max_bytes} bytes");
    let manifest: Manifest = serde_json::from_slice(data).context("parse proof cell manifest")?;
    ensure!(manifest.matches_cursor(cursor_version),
        "proof manifest cursorVersion does not match the requested staffing order");
    let cells = match (manifest.prefixes, manifest.cells) {
        (Some(prefixes), None) => prefixes.into_iter().map(|prefix| proof::RootCell {
            prefix, next_digit: None, tail: None,
        }).collect(),
        (None, Some(cells)) => cells,
        _ => anyhow::bail!("proof cover requires exactly one of prefixes or cells"),
    };
    ensure!((1..=max_cells).contains(&cells.len()), "proof manifest must contain 1..={max_cells} cells");
    Ok(cells)
}

pub(crate) fn verify(
    path: &Path,
    state: &PlayerState,
    package: &Package,
    options: Options,
    request: proof::Request,
) -> Result<Value> {
    let cells = load_cells(path, request.cursor_version, ManifestUse::FullCover)?;
    let preparation = std::rc::Rc::new(proof::RootPreparation::default());
    let parents = project_root_cover(&cells);
    let mut tails = VerifiedTails::default();
    let mut global_rank = None;
    let mut global: Option<Value> = None;
    let mut checked_radices: Option<Vec<usize>> = None;
    let mut empty = 0;
    let mut dominated = 0;
    let mut evaluations = 0_u64;
    // Limit is per independently replayed cell, not aggregate coverage.
    for (index, scope) in cells.iter().enumerate() {
        let mut cell_request = request.clone();
        cell_request.root_cell = Some(scope.clone());
        cell_request.preparation = Some(preparation.clone());
        let result = planner::solve(
            state,
            package,
            options.clone(),
            true,
            planner::Check::Proof(cell_request),
        );
        let report = match result {
            Ok(plan) => plan.details.context("missing proof report")?,
            Err(error) => match error.downcast::<proof::EmptyCell>() {
                Ok(cell) => {
                    ensure!(
                        cell.version == request.cursor_version
                            && &cell.scope == scope
                            && cell.binding == request.binding,
                        "infeasible cell identity differs from its request"
                    );
                    checked_frame(&mut checked_radices, cell.radices, &parents)?;
                    tails.record(scope, cell.tail_radices)?;
                    evaluations = evaluations
                        .checked_add(u64::try_from(cell.evaluated)?)
                        .context("proof evaluation count overflow")?;
                    empty += 1;
                    continue;
                }
                Err(other) => {
                    return Err(other).with_context(|| format!("recheck proof cell {}", index + 1));
                }
            },
        };
        let proof = &report["optimalityProof"];
        let cell = &proof["rootCell"];
        ensure!(
            (request.seed.is_none() || proof["initialWitnessReplayed"] == true)
                && report["replay"]["verified"] == true,
            "proof cell {} has no verified feasible reference",
            index + 1
        );
        ensure!(
            cell["complete"] == true
                && cell["version"] == request.cursor_version
                && cell["binding"] == request.binding
                && cell["prefix"] == json!(scope.prefix)
                && cell["nextDigit"] == json!(scope.next_digit)
                && cell["tail"] == json!(scope.tail),
            "proof cell {} did not finish",
            index + 1
        );
        let radices: Vec<usize> =
            Deserialize::deserialize(&cell["radices"]).context("invalid frame radices")?;
        checked_frame(&mut checked_radices, radices, &parents)?;
        let tail_radices = Deserialize::deserialize(&cell["tailRadices"]).context("invalid terminal radices")?;
        tails.record(scope, tail_radices)?;
        let rank: [&str; 6] =
            Deserialize::deserialize(&proof["lowerRank"]).context("missing feasible rank")?;
        if cell["referenceOnly"] == true {
            ensure!(request.seed.is_some() && cell["referenceRank"] == proof["lowerRank"] && cell["localLowerRank"].is_null(),
                "cell reference is not an independently replayed global seed");
            dominated += 1;
        }
        ensure!(
            cell["upperRank"] == proof["lowerRank"],
            "root cell upper rank differs from its replayed lower rank"
        );
        let mut order = [0i128; 6];
        for (position, value) in rank.iter().enumerate() {
            order[position] = value.parse().context("invalid proof rank")?;
        }
        if global_rank.is_none_or(|old| order > old) {
            global_rank = Some(order);
            global = Some(json!({"rank": rank, "certificate": proof["certificate"]}));
        }
        evaluations = evaluations
            .checked_add(
                proof["evaluated"]
                    .as_u64()
                    .context("invalid proof evaluation count")?,
            )
            .context("proof evaluation count overflow")?;
    }
    let terminal_frames = tails.verify()?;
    Ok(json!({
        "kind": "independently_verified_root_cell_cover","cursorVersion":request.cursor_version, "complete": true,
        "fullLexicographicRankProven": global.is_some(), "provenOptimal": global.is_some(),
        "infeasible": global.is_none(), "verifiedInfeasibleCells": empty, "verifiedDominatedCells": dominated,
        "binding": request.binding, "verifiedCells": cells.len(), "verifiedTerminalFrames": terminal_frames,
        "evaluated": evaluations, "optimal": global,
        "preparedEnvelopeBuilds": preparation.builds.get(),
    }))
}

/// Independently evaluate a worklist without claiming that it covers
/// anything beyond the requested cells. Open cells stay open.
pub(crate) fn scan(
    path: &Path, state: &PlayerState, package: &Package, options: Options, request: proof::Request,
) -> Result<Value> {
    let cells = load_cells(path, request.cursor_version, ManifestUse::Worklist)?;
    let preparation = std::rc::Rc::new(proof::RootPreparation::default());
    let mut results = Vec::with_capacity(cells.len());
    let mut shape: Option<Vec<usize>> = None;
    let mut best: Option<([i128; 6], Value)> = None;
    let mut reference: Option<[String; 6]> = None;
    let mut reused_reference = 0;
    let remember = |cell_radices: Vec<usize>, shape: &mut Option<Vec<usize>>, scope: &proof::RootCell| -> Result<()> {
        scope.compile(&cell_radices)?;
        if let Some(expected) = shape {
            ensure!(*expected == cell_radices, "root frame changed during cell scan");
        } else {
            *shape = Some(cell_radices);
        }
        Ok(())
    };
    for (index, scope) in cells.iter().enumerate() {
        let mut cell_request = request.clone();
        cell_request.root_cell = Some(scope.clone());
        cell_request.preparation = Some(preparation.clone());
        match planner::solve(state, package, options.clone(), true, planner::Check::Proof(cell_request)) {
            Ok(plan) => {
                let report = plan.details.context("missing cell scan report")?;
                let p = &report["optimalityProof"];
                let cell = &p["rootCell"];
                ensure!(cell["version"] == request.cursor_version && cell["binding"] == request.binding
                    && cell["prefix"] == json!(scope.prefix) && cell["nextDigit"] == json!(scope.next_digit)
                    && cell["tail"] == json!(scope.tail)
                    && report["provenOptimal"] == false && report["replay"]["verified"] == true,
                    "cell scan returned a different or unverified cell");
                let radices = Deserialize::deserialize(&cell["radices"]).context("invalid scan frame radices")?;
                remember(radices, &mut shape, scope)?;
                let rank: [&str; 6] = Deserialize::deserialize(&p["lowerRank"]).context("missing scan witness rank")?;
                let mut numeric = [0i128; 6];
                for (rank, numeric) in rank.iter().zip(&mut numeric) {
                    *numeric = rank.parse().context("invalid scan witness rank")?;
                }
                reused_reference += usize::from(p["reusedScopedReferenceReplay"] == true);
                let reference_only = cell["referenceOnly"] == true;
                if !cell["referenceRank"].is_null() {
                    let seen: [&str; 6] = Deserialize::deserialize(&cell["referenceRank"])
                        .context("invalid scoped reference rank")?;
                    ensure!(request.seed.is_some() && p["initialWitnessReplayed"] == true,
                        "unverified external reference in cell scan");
                    ensure!(reference.as_ref().is_none_or(|old| old.each_ref().map(String::as_str) == seen), "proof reference rank changed");
                    if reference_only {
                        ensure!(seen == rank && cell["localLowerRank"].is_null(), "external reference was reported as a local witness");
                    }
                    reference.get_or_insert_with(|| seen.map(str::to_owned));
                } else { ensure!(!reference_only, "missing reference for scope-only result"); }
                let status = if !reference_only { "witness" }
                    else if cell["complete"] == true { "dominated" } else { "unknown" };
                results.push(json!({"scope": scope, "status":status, "complete": cell["complete"],
                    "evaluated": p["evaluated"], "firstTurnBoundary":p["firstTurnBoundary"], "lowerRank": cell["localLowerRank"], "upperRank": cell["upperRank"],
                    "referenceRank": cell["referenceRank"],
                    "tailRadices": cell["tailRadices"], "nextUnresolved": cell["nextUnresolved"],
                    "prunedGoldPackingPrefixes": p["prunedGoldPackingPrefixes"], "prunedPremiumCrewOrderPrefixes": p["prunedPremiumCrewOrderPrefixes"],
                    "prunedPostActionFactoryChoices": p["prunedPostActionFactoryChoices"],
                    "prunedJointFactoryRecipePrefixes": p["prunedJointFactoryRecipePrefixes"]}));
                if !reference_only && best.as_ref().is_none_or(|(older, _)| numeric > *older) {
                    best = Some((numeric, report));
                }
            }
            Err(error) => match error.downcast::<proof::EmptyCell>() {
                Ok(cell) => {
                    ensure!(cell.version == request.cursor_version && &cell.scope == scope && cell.binding == request.binding,
                        "cell scan returned a different infeasible cell");
                    remember(cell.radices, &mut shape, scope)?;
                    results.push(json!({"scope": scope, "status":"infeasible", "complete": true,
                        "evaluated": cell.evaluated, "firstTurnBoundary":cell.first_boundary, "tailRadices": cell.tail_radices,
                        "prunedGoldPackingPrefixes": cell.prunes.gold_packing, "prunedPremiumCrewOrderPrefixes": cell.prunes.premium_crew_order,
                        "prunedPostActionFactoryChoices": cell.prunes.post_action_factory,
                        "prunedJointFactoryRecipePrefixes": cell.prunes.joint_factory_recipe}));
                }
                Err(error) => match error.downcast::<proof::UnfinishedCell>() {
                    Ok(cell) => {
                        ensure!(cell.version == request.cursor_version && &cell.scope == scope && cell.binding == request.binding,
                            "open cell identity differs from its request");
                        let reason = cell.to_string();
                        remember(cell.radices, &mut shape, scope)?;
                        results.push(json!({"scope":scope, "status":"unknown", "complete":false,
                            "reason":reason, "evaluated":cell.evaluated, "firstTurnBoundary":cell.first_boundary, "tailRadices":cell.tail_radices, "nextUnresolved":cell.next_unresolved,
                            "prunedGoldPackingPrefixes": cell.prunes.gold_packing, "prunedPremiumCrewOrderPrefixes": cell.prunes.premium_crew_order,
                        "prunedPostActionFactoryChoices": cell.prunes.post_action_factory,
                        "prunedJointFactoryRecipePrefixes": cell.prunes.joint_factory_recipe}));
                    }
                    Err(error) => {
                        let reason = error.to_string();
                        ensure!(reason.contains("soft time limit during baseline")
                            || reason.contains("proof witness replay hit the soft time limit"), "scan cell {} failed: {error:#}", index + 1);
                        results.push(json!({"scope": scope, "status":"unknown", "complete": false, "reason": reason}));
                    }
                }
            },
        }
    }
    let mut report = json!({
        "kind":"independently_evaluated_root_cells","cursorVersion":request.cursor_version, "provenOptimal": false,
        "binding": request.binding, "radices": shape, "preparedEnvelopeBuilds": preparation.builds.get(),
        "openingGoldRequirement": preparation.opening_gold_diagnostics.borrow().as_ref(),
        "comparisonProductionWork": preparation.compared_recipe_diagnostics.borrow().as_ref(),
        "rootRecipeTrajectoryUpperRanks": preparation.recipe_diagnostics.borrow().as_ref().map(|v| &v["upperRanks"]),
        "rootRecipeMinimumOpeningRatesPer10000": preparation.recipe_diagnostics.borrow().as_ref()
            .map(|v| &v["minimumOpeningRatesPer10000"]),
        "rootRecipeMinimumFirstRatesByPairPer10000": preparation.recipe_diagnostics.borrow().as_ref()
            .map(|v| &v["minimumFirstRatesByPairPer10000"]),
        "rootRecipeMinimumFinalRatesPer10000": preparation.recipe_diagnostics.borrow().as_ref()
            .map(|v| &v["minimumFinalRatesPer10000"]),
        "results": null, "bestWitness": null, "replayedReferenceRank": reference, "reusedReferenceProofs": reused_reference,
    });
    report["results"] = Value::Array(results);
    if let Some((_, witness)) = best {
        report["bestWitness"] = witness;
    }
    Ok(report)
}


fn checked_frame(
    known: &mut Option<Vec<usize>>,
    radices: Vec<usize>,
    cells: &[proof::RootCell],
) -> Result<()> {
    if let Some(expected) = known {
        ensure!(
            *expected == radices,
            "root frame changed during cover verification"
        );
    } else {
        validate_cover(&radices, cells)?;
        *known = Some(radices);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(p: &[usize]) -> proof::RootCell {
        proof::RootCell { prefix: p.to_vec(), next_digit: None, tail: None }
    }
    fn interval(p: &[usize], lo: usize, hi: usize) -> proof::RootCell {
        proof::RootCell { prefix: p.to_vec(), next_digit: Some([lo, hi]), tail: None }
    }
    fn nested(root: usize, tail: proof::RootCell) -> proof::RootCell {
        proof::RootCell { prefix: vec![root], next_digit: None, tail: Some(Box::new(tail)) }
    }

    #[test]
    fn nested_tiles_derive_a_separate_terminal_space_per_root_vector() {
        let a0 = nested(0, interval(&[], 0, 1));
        let a1 = nested(0, interval(&[], 1, 3));
        let b = nested(1, interval(&[], 0, 2));
        let scopes = [a0.clone(), a1.clone(), b.clone()];
        validate_cover(&[2], &project_root_cover(&scopes)).unwrap();
        let mut good = VerifiedTails::default();
        good.record(&a0, Some(vec![3])).unwrap();
        good.record(&a1, Some(vec![3])).unwrap();
        good.record(&b, Some(vec![2])).unwrap();
        assert_eq!(good.verify().unwrap(), 2);
        let mut gap = VerifiedTails::default();
        gap.record(&a0, Some(vec![3])).unwrap();
        assert!(gap.verify().is_err());
        let mut overlap = VerifiedTails::default();
        overlap.record(&a0, Some(vec![3])).unwrap();
        overlap.record(&a1, Some(vec![3])).unwrap();
        overlap.record(&a1, Some(vec![3])).unwrap();
        assert!(overlap.verify().is_err());
        assert!(validate_cover(&[2], &project_root_cover(&[a0.clone(), point(&[0]), b.clone()])).is_err());
        assert!(VerifiedTails::default().record(&a0, None).is_err());
        let mut changed = VerifiedTails::default();
        changed.record(&a0, Some(vec![3])).unwrap();
        assert!(changed.record(&a1, Some(vec![4])).is_err());
        assert!(a0.compile(&[2, 2]).is_err());
        assert!(nested(0, b).compile(&[2]).is_err());
    }

    #[test]
    fn tile_exactly_once_even_with_mixed_depth_and_units() {
        let r = [2, 1, 3];
        let valid = vec![point(&[1]), point(&[0, 0, 2]), point(&[0, 0, 0]), point(&[0, 0, 1])];
        assert!(validate_cover(&r, &valid).is_ok());
        for i in 0..valid.len() {
            let mut missing = valid.clone();
            missing.remove(i);
            assert!(validate_cover(&r, &missing).is_err());
            let mut duplicate = valid.clone();
            duplicate.push(valid[i].clone());
            assert!(validate_cover(&r, &duplicate).is_err());
        }
        for bad in [
            point(&[]), point(&[2]), point(&[1, 0]), point(&[1, 1]), point(&[0, 0, 3]), point(&[0, 0, 0, 0]),
        ] {
            let mut overlap = valid.clone();
            overlap.push(bad);
            assert!(validate_cover(&r, &overlap).is_err());
        }
    }

    #[test]
    fn full_cover_accepts_more_cells_than_an_interactive_worklist() {
        let count = 4097;
        let data = serde_json::to_vec(&json!({
            "cursorVersion":5, "prefixes":(0..count).map(|i| vec![i]).collect::<Vec<_>>()
        })).unwrap();
        assert!(parse_cells(&data, 5, ManifestUse::Worklist).is_err());
        let cells = parse_cells(&data, 5, ManifestUse::FullCover).unwrap();
        assert_eq!(cells.len(), count);
        assert!(validate_cover(&[count], &cells).is_ok());
        assert!(validate_cover(&[count + 1], &cells).is_err());
    }

    #[test]
    fn a_manifest_cannot_reinterpret_a_different_staffing_order() {
        let old: Manifest = serde_json::from_str(r#"{"prefixes":[[]]}"#).unwrap();
        let trade: Manifest = serde_json::from_str(r#"{"cursorVersion":5,"prefixes":[[]]}"#).unwrap();
        assert!(old.matches_cursor(4));
        assert!(!old.matches_cursor(5));
        assert!(trade.matches_cursor(5));
        assert!(!trade.matches_cursor(4));
    }

    #[test]
    fn mixed_ranges_reject_gaps_overlaps_and_bad_bounds() {
        let r = [2, 1, 3];
        let valid = vec![interval(&[1, 0], 1, 3), point(&[1, 0, 0]), interval(&[], 0, 1)];
        assert!(validate_cover(&r, &valid).is_ok());
        assert!(validate_cover(&r, &[interval(&[], 0, 2)]).is_ok());
        assert!(validate_cover(&r, &[interval(&[], 0, 1)]).is_err());
        assert!(validate_cover(&r, &[interval(&[], 1, 2)]).is_err());
        for i in 0..valid.len() {
            let mut hole = valid.clone();
            hole.remove(i);
            assert!(validate_cover(&r, &hole).is_err());
        }
        let mut overlap = valid.clone();
        overlap.push(point(&[1, 0, 2]));
        assert!(validate_cover(&r, &overlap).is_err());
        for bad in [interval(&[1, 0], 0, 0), interval(&[1, 0], 1, 4), interval(&[1, 0, 0], 0, 1)] {
            assert!(validate_cover(&r, &[bad]).is_err());
        }
    }
}
