use crate::prelude::*;

pub const FAVOR_TABLE: &str = "favor_table";
pub const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";

/// 信赖点可能由加成累积为小数；达到整点门槛才提升显示百分比。
pub fn whole_points(points: f64) -> i64 {
    points.floor().max(0.0) as i64
}

pub struct FavorCurve(Vec<(i64, i64)>);

impl FavorCurve {
    pub fn from_package(package: &Package) -> RuleResult<std::sync::Arc<Self>> {
        package.cached_projection(|| Self::read(package).map(std::sync::Arc::new))
            .as_ref().clone().or_internal("内容包信赖曲线缺失或档位无效")
    }

    fn read(package: &Package) -> Option<Self> {
        let root = package.root_record(FAVOR_TABLE, FAVOR_CLASS)?;
        let cap = root.i64("MaxFavor").filter(|value| *value > 0)?;
        let rows = root.list("FavorFrames")?;
        let mut frames = Vec::with_capacity(rows.len());
        for index in 0..rows.len() {
            let data = rows.table(index)?.table("Data")?;
            // 首帧的两个零在 FlatBuffers 中都可省略，其余档位必须提供真实阈值。
            let scalar = |key| data.i64(key).or_else(|| {
                (index == 0 && !data.has(key)).then_some(0)
            });
            let (point, percent) = (scalar("FavorPoint")?, scalar("Percent")?);
            if index == 0 && (point, percent) != (0, 0) { return None }
            if frames.last().is_some_and(|&(prev_point, prev_percent)| point <= prev_point || percent < prev_percent) {
                return None;
            }
            frames.push((point, percent));
        }
        (frames.last()?.0 == cap).then_some(Self(frames))
    }

    pub fn percent(&self, points: i64) -> i64 {
        let above = self.0.partition_point(|&(point, _)| point <= points.max(0));
        self.0[above - 1].1
    }

    pub fn points_for_percent(&self, target: i64) -> Option<i64> {
        if target < 0 { return None }
        let first = self.0.partition_point(|&(_, percent)| percent < target);
        self.0.get(first).map(|&(point, _)| point)
    }

    pub fn percent_counts(&self, points: impl Iterator<Item = i64>) -> Vec<(i64, i64)> {
        let mut counts = std::collections::BTreeMap::<i64, i64>::new();
        for point in points {
            *counts.entry(self.percent(point)).or_default() += 1;
        }
        counts.into_iter().collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FavorChange {
    pub before: f64,
    pub after: f64,
}

#[derive(Default)]
struct FavorFamilies(std::collections::HashMap<String, std::sync::Arc<[String]>>);

pub fn family(package: &Package, id: &str) -> Option<std::sync::Arc<[String]>> {
    let families = package.cached_projection(|| {
        let mut out = FavorFamilies::default();
        let keys = some_or!(package.keys("char_meta_table", "SpCharGroups"), return out);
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

/// 旧档中的共享信赖可能分散在不同形态，取最高值以免重复累计。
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

pub fn shared_for_display(state: &mut PlayerState, package: &Package, id: &str) -> Option<f64> {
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
) -> RuleResult<FavorChange> {
    let before = existing_shared_points(state, members, owning);
    let after = apply_cap(before, gain, cap);
    let value = stored_points(after);
    crate::ext::ext_set(state, &["favor", "shared", &members[0]], value.clone())?;
    for (inst, _) in owning {
        state.set_value(&["troop", "chars", inst, "favorPoint"], &value)?;
    }
    for id in members {
        if owning.iter().any(|(_, owned)| owned == id)
            || state.contains(&["troop", "charGroup", id, "favorPoint"])
        {
            state.set_value(&["troop", "charGroup", id, "favorPoint"], &value)?;
        }
    }
    Ok(FavorChange { before, after })
}

fn apply_cap(before: f64, gain: f64, cap: Option<i64>) -> f64 {
    let adjusted = before + gain.max(0.0);
    cap.map_or(adjusted, |cap| before.max(adjusted.min(cap as f64)))
}

/// 编队中的两个形态分别贡献信赖。
pub fn add_points(
    state: &mut PlayerState,
    package: Option<&Package>,
    inst: &str,
    gain: f64,
    cap: Option<i64>,
) -> RuleResult<Option<FavorChange>> {
    let Some(id) = state.get_str(&["troop", "chars", inst, "charId"]).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if let Some(members) = package.and_then(|package| family(package, &id)) {
        let owning = owners(state, &members);
        return apply_shared(state, &members, &owning, gain, cap).map(Some);
    }
    if cap.is_none() {
        let before = state.add_favor_point(inst, &id, gain)?;
        return Ok(Some(FavorChange { before, after: before + gain }));
    }
    let before = state.get_f64(&["troop", "chars", inst, "favorPoint"]).unwrap_or(0.0);
    let before = before.max(state.get_f64(&["troop", "charGroup", &id, "favorPoint"]).unwrap_or(0.0));
    let after = apply_cap(before, gain, cap);
    let value = stored_points(after);
    state.set_value(&["troop", "chars", inst, "favorPoint"], &value)?;
    state.set_value(&["troop", "charGroup", &id, "favorPoint"], value)?;
    Ok(Some(FavorChange { before, after }))
}

pub fn seed_acquired(state: &mut PlayerState, package: &Package, id: &str) -> RuleResult {
    if let Some(members) = family(package, id) {
        let owning = owners(state, &members);
        apply_shared(state, &members, &owning, 0.0, None)?;
    }
    Ok(())
}

pub fn reconcile_import(state: &mut PlayerState, package: &Package) -> RuleResult {
    let marker = &["favor", "sharedContentV1"];
    if crate::ext::ext_get_str(state, marker)
        .as_deref() == Some(package.content_hash.as_str())
    {
        return Ok(());
    }
    // Shared favor writes never change ownership. Read the roster once and keep the same
    // lexical instance order for both family application and per-operator updates.
    let mut roster: Vec<_> = state
        .object_rows(&["troop", "chars"])
        .into_iter()
        .flatten()
        .filter_map(|(inst, row)| Some((inst.to_string(), row.get_str("charId")?.into_owned())))
        .collect();
    roster.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut done = std::collections::BTreeSet::new();
    for (_, id) in &roster {
        if let Some(members) = family(package, id) {
            if done.insert(members[0].clone()) {
                let owning: Vec<_> = roster
                    .iter()
                    .filter(|(_, owned)| members.binary_search(owned).is_ok())
                    .cloned()
                    .collect();
                apply_shared(state, &members, &owning, 0.0, None)?;
            }
        }
    }
    crate::ext::ext_set(state, marker, serde_json::json!(package.content_hash))?;
    Ok(())
}
