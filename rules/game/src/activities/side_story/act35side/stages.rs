use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::activities::shared::{
    window::validated_times,
    tables::{detail_entries, dictionary, verified_basic},
};

use super::content::ACTIVITY_TYPE;

#[derive(Default)]
struct StageWindows(BTreeMap<String, Vec<Window>>);

struct Window {
    id: String,
    from: i64,
    through: i64,
}

struct Edition<'a> {
    id: &'a str,
    anchor: &'a str,
    from: i64,
    through: i64,
    zones: Vec<&'a str>,
}

impl StageWindows {
    fn compile(package: &Package) -> Self {
        let editions: Vec<_> = detail_entries(package, "TypeAct35SideData")
            .filter_map(|(id, row)| {
                let (from, through, _) = validated_times(verified_basic(package, id, ACTIVITY_TYPE)?)?;
                let anchor = row.table("ConstData")?.str("UnlockLevelId")?;
                let zones = dictionary(row, "ZoneAdditionDataMap")
                    .filter(|(id, row)| row.str("ZoneId") == Some(*id))
                    .map(|(id, _)| id)
                    .collect();
                Some(Edition { id, anchor, from, through, zones })
            })
            .collect();
        let mut result = BTreeMap::new();
        for source in &editions {
            for zone in &source.zones {
                let Some(suffix) = zone.strip_prefix(source.id) else {
                    continue;
                };
                let variants = editions
                    .iter()
                    // Editions must share the same official entry stage and declare
                    // the counterpart zone in their own content data.
                    .filter(|edition| edition.anchor == source.anchor)
                    .filter_map(|edition| {
                        let id = format!("{}{}", edition.id, suffix);
                        if !edition.zones.contains(&id.as_str()) {
                            return None;
                        }
                        let window = package.zone_valid_info(&id)?;
                        let from = edition.from.max(window.i64("StartTs")?);
                        let through = edition.through.min(window.i64("EndTs")?);
                        (from <= through).then_some(Window { id, from, through })
                    })
                    .collect();
                result.insert((*zone).to_owned(), variants);
            }
        }
        Self(result)
    }
}

enum StageAccess<'a> {
    Event(String),
    Archive(&'a str),
    Closed,
}

fn stage_access<'a>(package: &'a Package, stage: &str, now: i64) -> Option<StageAccess<'a>> {
    let zone = package.stage(stage)?.str("ZoneId")?;
    let index = package.cached_projection(|| StageWindows::compile(package));
    let source = index.0.get(zone)?;
    if let Some(active) = source.iter()
        .filter(|period| (period.from..=period.through).contains(&now))
        .max_by_key(|period| period.from)
    {
        return Some(StageAccess::Event(active.id.clone()));
    }
    Some(dtnext_rules_core::activity::retro::stage_archive(package, stage, now)
        .map_or(StageAccess::Closed, StageAccess::Archive))
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    stage_access(package, stage, now).map(|access| !matches!(access, StageAccess::Closed))
}

pub(crate) fn live_zone(package: &Package, stage: &str, now: i64) -> Option<String> {
    match stage_access(package, stage, now)? {
        StageAccess::Event(zone) => Some(zone),
        _ => None,
    }
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    match stage_access(package, stage, now) {
        None | Some(StageAccess::Event(_)) => true,
        Some(StageAccess::Archive(id)) => dtnext_rules_core::activity::retro::block_open(state, id),
        Some(StageAccess::Closed) => false,
    }
}
