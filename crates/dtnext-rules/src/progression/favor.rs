use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

pub const FAVOR_TABLE: &str = "favor_table";
pub const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";

fn frames(root: Option<Record<'_>>) -> impl Iterator<Item = Record<'_>> {
    root.and_then(|root| root.list("FavorFrames"))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)?.table("Data")))
}

fn max_favor(root: Option<Record<'_>>) -> i64 {
    root.and_then(|row| row.i64("MaxFavor"))
        .unwrap_or(crate::DEFAULT_MAX_FAVOR)
}

/// 信赖点可能由加成累积为小数；达到整点门槛才提升显示百分比。
pub(super) fn whole_points(points: f64) -> i64 {
    points.floor().max(0.0) as i64
}

/// 同一信赖点数只查一次内容表，同时保留重复干员实例的计数。
pub(super) fn percent_counts(package: &Package, points: impl Iterator<Item = i64>) -> Vec<(i64, i64)> {
    let mut counts = std::collections::HashMap::<i64, i64>::new();
    for point in points {
        *counts.entry(point).or_default() += 1;
    }
    counts.into_iter().map(|(point, count)| (percent(package, point), count)).collect()
}

fn percent(package: &Package, points: i64) -> i64 {
    let Some(root) = package.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    if points >= max_favor(Some(root)) {
        return 200;
    }
    frames(Some(root))
        .filter(|row| points >= row.i64("FavorPoint").unwrap_or(i64::MAX))
        .filter_map(|row| row.i64("Percent"))
        .last()
        .unwrap_or(0)
}

pub(super) fn points_for_percent(package: &Package, percent: i64) -> i64 {
    let root = package.root_record(FAVOR_TABLE, FAVOR_CLASS);
    match frames(root).find(|row| row.i64("Percent").unwrap_or(-1) >= percent) {
        Some(row) => row.i64("FavorPoint").unwrap_or(0),
        None => ((percent as f64 / 200.0) * max_favor(root) as f64).ceil() as i64,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FavorChange {
    pub before: f64,
    pub after: f64,
}

#[derive(Default)]
struct FavorFamilies(std::collections::HashMap<String, std::sync::Arc<[String]>>);

pub(crate) fn family(package: &Package, id: &str) -> Option<std::sync::Arc<[String]>> {
    let families = package.cached_projection(|| {
        let mut out = FavorFamilies::default();
        // SpCharGroups values are vectors of strings, not vectors of records.
        let Some(keys) = package.keys("char_meta_table", "SpCharGroups") else {
            return out;
        };
        for key in keys {
            let Some(members) = package.record_string_list("char_meta_table", "SpCharGroups", &key) else { continue };
            let mut ids = (0..members.len()).filter_map(|i| members.str(i))
                .filter(|id| !id.is_empty()).map(str::to_owned).collect::<Vec<_>>();
            ids.push(key);
            ids.sort_unstable();
            ids.dedup();
            if ids.len() > 1 {
                let ids: std::sync::Arc<[String]> = ids.into();
                for id in ids.iter() {
                    out.0.entry(id.clone()).or_insert_with(|| ids.clone());
                }
            }
        }
        out
    });
    families.0.get(id).cloned()
}

fn stored_points(points: f64) -> serde_json::Value {
    if points.fract() == 0.0 && points < i64::MAX as f64 {
        serde_json::json!(points as i64)
    } else {
        serde_json::json!(points)
    }
}

fn owners(state: &mut PlayerState, members: &[String]) -> Vec<(String, String)> {
    state.object_keys(&["troop", "chars"]).into_iter().flatten()
        .filter_map(|inst| {
            let id = state.get_str(&["troop", "chars", &inst, "charId"])?;
            members.binary_search(&id).ok().map(|_| (inst, id))
        }).collect()
}

/// A legacy split value may be lower or higher than the canonical value after an import.
/// Keep the highest observed value (never add historical copies), then mirror the result.
fn existing_shared_points(
    state: &mut PlayerState,
    members: &[String],
    owning: &[(String, String)],
) -> f64 {
    let canonical = &members[0];
    let mut points = crate::ext::ext_get(state, &["favor", "shared", canonical])
        .and_then(|value| value.as_f64()).unwrap_or(0.0);
    for (inst, _) in owning {
        points = points.max(state.get_f64(&["troop", "chars", inst, "favorPoint"]).unwrap_or(0.0));
    }
    for id in members {
        points = points.max(state.get_f64(&["troop", "charGroup", id, "favorPoint"]).unwrap_or(0.0));
    }
    points.max(0.0)
}

pub(crate) fn shared_for_display(state: &mut PlayerState, package: &Package, id: &str) -> Option<f64> {
    let members = family(package, id)?;
    let owning = owners(state, &members);
    Some(existing_shared_points(state, &members, &owning))
}

fn apply_shared(
    state: &mut PlayerState,
    members: &[String],
    owning: &[(String, String)],
    gain: f64,
    cap: Option<i64>,
) -> Result<FavorChange, crate::RuleError> {
    let before = existing_shared_points(state, members, owning);
    let after = apply_cap(before, gain, cap);
    let value = stored_points(after);
    crate::ext::ext_set(state, &["favor", "shared", &members[0]], value.clone())?;
    for (inst, _) in owning {
        state.set_value(&["troop", "chars", inst, "favorPoint"], value.clone())?;
    }
    for id in members {
        if owning.iter().any(|(_, owned)| owned == id)
            || state.contains(&["troop", "charGroup", id, "favorPoint"])
        {
            state.set_value(&["troop", "charGroup", id, "favorPoint"], value.clone())?;
        }
    }
    Ok(FavorChange { before, after })
}

fn apply_cap(before: f64, gain: f64, cap: Option<i64>) -> f64 {
    let adjusted = before + gain.max(0.0);
    cap.map_or(adjusted, |cap| before.max(adjusted.min(cap as f64)))
}

/// Add one instance's contribution. Two forms in one squad each call this once.
pub(crate) fn add_points(
    state: &mut PlayerState,
    package: Option<&Package>,
    inst: &str,
    gain: f64,
    cap: Option<i64>,
) -> Result<Option<FavorChange>, crate::RuleError> {
    let Some(id) = state.get_str(&["troop", "chars", inst, "charId"]).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if let Some(members) = package.and_then(|package| family(package, &id)) {
        let owning = owners(state, &members);
        return apply_shared(state, &members, &owning, gain, cap).map(Some);
    }
    let before = state.get_f64(&["troop", "chars", inst, "favorPoint"]).unwrap_or(0.0);
    if cap.is_none() {
        return Ok(state.add_favor_point(inst, gain).then_some(FavorChange { before, after: before + gain }));
    }
    let before = before.max(state.get_f64(&["troop", "charGroup", &id, "favorPoint"]).unwrap_or(0.0));
    let after = apply_cap(before, gain, cap);
    let value = stored_points(after);
    state.set_value(&["troop", "chars", inst, "favorPoint"], value.clone())?;
    state.set_value(&["troop", "charGroup", &id, "favorPoint"], value)?;
    Ok(Some(FavorChange { before, after }))
}

pub(crate) fn seed_acquired(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
) -> Result<(), crate::RuleError> {
    if let Some(members) = family(package, id) {
        let owning = owners(state, &members);
        apply_shared(state, &members, &owning, 0.0, None)?;
    }
    Ok(())
}

/// One pass per content version reconciles split older saves before publishing full data.
pub(crate) fn reconcile_import(
    state: &mut PlayerState,
    package: &Package,
) -> Result<(), crate::RuleError> {
    let marker = &["favor", "sharedContentV1"];
    if crate::ext::ext_get_str(state, marker)
        .as_deref() == Some(package.content_hash.as_str())
    {
        return Ok(());
    }
    let mut done = std::collections::BTreeSet::new();
    for inst in state.object_keys(&["troop", "chars"]).into_iter().flatten() {
        let Some(id) = state.get_str(&["troop", "chars", &inst, "charId"]) else { continue };
        if let Some(members) = family(package, &id) {
            if done.insert(members[0].clone()) {
                let owning = owners(state, &members);
                apply_shared(state, &members, &owning, 0.0, None)?;
            }
        }
    }
    crate::ext::ext_set(state, marker, serde_json::json!(package.content_hash))?;
    Ok(())
}
