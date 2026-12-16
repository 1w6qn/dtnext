//! Exact prefix covers. The manifest contains only work requests, never
//! certificates or cursor flags. Every cell is replayed from its root.
use crate::{Options, planner, proof};
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    prefixes: Vec<Vec<usize>>,
}

fn validate_cover(radices: &[usize], prefixes: &[Vec<usize>]) -> Result<()> {
    ensure!(!prefixes.is_empty(), "empty proof cover");
    let mut ordered: Vec<_> = prefixes.iter().map(Vec::as_slice).collect();
    ordered.sort_unstable();
    ensure!(
        ordered.iter().all(|prefix| !prefix.is_empty()
            && prefix.len() <= radices.len()
            && prefix
                .iter()
                .zip(radices)
                .all(|(digit, radix)| digit < radix)),
        "proof cell prefix is outside the canonical frame"
    );
    check(radices, 0, &ordered)
}

fn check(radices: &[usize], depth: usize, sorted: &[&[usize]]) -> Result<()> {
    if sorted.first().is_some_and(|p| p.len() == depth) {
        ensure!(sorted.len() == 1, "proof cells overlap");
        return Ok(());
    }
    let radix = *radices
        .get(depth)
        .context("proof cover exceeds the canonical frame")?;
    let mut groups = sorted.chunk_by(|a, b| a[depth] == b[depth]);
    for digit in 0..radix {
        let group = groups.next().context("proof cover leaves a gap")?;
        ensure!(group[0][depth] == digit, "proof cover leaves a gap");
        check(radices, depth + 1, group)?;
    }
    ensure!(groups.next().is_none(), "proof cover has extra branches");
    Ok(())
}

pub(crate) fn verify(
    path: &Path,
    state: &PlayerState,
    package: &Package,
    options: Options,
    request: proof::Request,
) -> Result<Value> {
    const MAX_BYTES: u64 = 1 << 20;
    const MAX_CELLS: usize = 4096;
    let mut bytes = std::io::Read::take(
        std::fs::File::open(path).context("open proof cover")?,
        MAX_BYTES + 1,
    );
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut bytes, &mut data)?;
    ensure!(data.len() as u64 <= MAX_BYTES, "proof cover exceeds 1 MiB");
    let manifest: Manifest = serde_json::from_slice(&data).context("parse proof cell manifest")?;
    ensure!(
        (1..=MAX_CELLS).contains(&manifest.prefixes.len()),
        "proof cover has an invalid cell count"
    );
    ensure!(
        manifest.prefixes.iter().all(|p| !p.is_empty()),
        "proof cells must have nonempty prefixes"
    );
    let mut global_rank = None;
    let mut global: Option<Value> = None;
    let mut checked_radices: Option<Vec<usize>> = None;
    let mut empty = 0;
    let mut evaluations = 0_u64;
    // Limit is per independently replayed cell, not aggregate coverage.
    for (index, prefix) in manifest.prefixes.iter().enumerate() {
        let mut cell_request = request.clone();
        cell_request.root_cell = prefix.clone();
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
                        cell.version == 4
                            && &cell.prefix == prefix
                            && cell.binding == request.binding,
                        "infeasible cell identity differs from its request"
                    );
                    checked_frame(&mut checked_radices, cell.radices, &manifest.prefixes)?;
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
                && cell["version"] == 4
                && cell["binding"] == request.binding
                && cell["prefix"] == json!(prefix),
            "proof cell {} did not finish",
            index + 1
        );
        let radices: Vec<usize> =
            serde_json::from_value(cell["radices"].clone()).context("invalid frame radices")?;
        checked_frame(&mut checked_radices, radices, &manifest.prefixes)?;
        let rank: [String; 6] =
            serde_json::from_value(proof["lowerRank"].clone()).context("missing feasible rank")?;
        ensure!(
            cell["upperRank"] == json!(rank),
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
    Ok(json!({
        "kind": "independently_verified_root_cell_cover", "complete": true,
        "fullLexicographicRankProven": global.is_some(), "provenOptimal": global.is_some(),
        "infeasible": global.is_none(), "verifiedInfeasibleCells": empty,
        "binding": request.binding, "verifiedCells": manifest.prefixes.len(),
        "evaluated": evaluations, "optimal": global,
    }))
}

fn checked_frame(
    known: &mut Option<Vec<usize>>,
    radices: Vec<usize>,
    prefixes: &[Vec<usize>],
) -> Result<()> {
    if let Some(expected) = known {
        ensure!(
            *expected == radices,
            "root frame changed during cover verification"
        );
    } else {
        validate_cover(&radices, prefixes)?;
        *known = Some(radices);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_cover;

    #[test]
    fn tile_exactly_once_even_with_mixed_depth_and_units() {
        let r = [2, 1, 3];
        let valid = vec![vec![1], vec![0, 0, 2], vec![0, 0, 0], vec![0, 0, 1]];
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
            vec![],
            vec![2],
            vec![1, 0],
            vec![1, 1],
            vec![0, 0, 3],
            vec![0, 0, 0, 0],
        ] {
            let mut overlap = valid.clone();
            overlap.push(bad);
            assert!(validate_cover(&r, &overlap).is_err());
        }
    }
}
