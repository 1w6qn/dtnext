use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_ROOT_CLASS, RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::PlayerState;

use crate::activities::shared::{
    window::validated_times,
    tables::{detail_entries, dictionary, verified_basic},
};

use super::content::ACTIVITY_TYPE;

#[derive(Default)]
struct StageWindows(BTreeMap<String, ZoneWindows>);

struct ZoneWindows {
    source_edition: String,
    variants: Vec<Window>,
}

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
                        let window = package.record("zone_table", "ZoneValidInfo", &id)?;
                        let from = edition.from.max(window.i64("StartTs")?);
                        let through = edition.through.min(window.i64("EndTs")?);
                        (from <= through).then_some(Window { id, from, through })
                    })
                    .collect();
                result.insert((*zone).to_owned(), ZoneWindows {
                    source_edition: source.id.to_owned(),
                    variants,
                });
            }
        }
        Self(result)
    }
}

fn linked_archive<'a>(
    package: &'a Package,
    stage: &str,
    source_edition: &str,
    now: i64,
) -> Option<&'a str> {
    let archived_zone = package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage)?.str("ZoneId")?;
    let root = package.root_record(RETRO_TABLE, RETRO_ROOT_CLASS)?;
    let mappings = root.list("ZoneToRetro")?;
    let id = (0..mappings.len())
        .filter_map(|i| mappings.table(i))
        .find(|entry| entry.str("Key") == Some(archived_zone))?
        .str("Value")?;
    let record = package.record(RETRO_TABLE, RETRO_ACT_LIST, id)?;
    let editions = record.list("LinkedActId")?;
    (record.i64("StartTime").is_some_and(|ts| ts > 0 && ts <= now)
        && (0..editions.len()).any(|i| editions.str(i) == Some(source_edition)))
        .then_some(id)
}

enum StageAccess<'a> {
    Event(String),
    Archive(&'a str),
    Closed,
}

fn stage_access<'a>(package: &'a Package, stage: &str, now: i64) -> Option<StageAccess<'a>> {
    let zone = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.str("ZoneId")?;
    let index = package.cached_projection(|| StageWindows::compile(package));
    let source = index.0.get(zone)?;
    if let Some(active) = source.variants.iter()
        .filter(|period| (period.from..=period.through).contains(&now))
        .max_by_key(|period| period.from)
    {
        return Some(StageAccess::Event(active.id.clone()));
    }
    Some(linked_archive(package, stage, &source.source_edition, now)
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

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    matches!(stage_access(package, stage, now), Some(StageAccess::Archive(_)))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    match stage_access(package, stage, now) {
        None | Some(StageAccess::Event(_)) => true,
        Some(StageAccess::Archive(retro)) => state.get(&["retro", "block", retro, "open"])
            .is_some_and(|open| open.as_bool() == Some(true) || open.as_i64() == Some(1)),
        Some(StageAccess::Closed) => false,
    }
}
