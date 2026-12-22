//! Explicit custom-layout geometry, never a substitute for the selected release.
//! The JSON stores only the topology; node indices and edges are expanded once.
use super::{Rogue6Construction, SunsetConstruction, VISIBLE_END};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::LazyLock;

type Rule = (i64, usize, usize);
type RawRange = (i64, usize, Option<usize>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    scope: String,
    floors: [Vec<Template>; 6],
    blindness: Template,
    portals: Vec<Template>,
    sunset: [Vec<Island>; 3],
    distances: [Vec<RawRange>; 6],
    blindness_distances: Vec<RawRange>,
    counts: [Vec<Rule>; 5],
    sunset_types: [Vec<i64>; 3],
    initial_action_points: [i64; 6],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Template {
    id: String,
    rows: Vec<String>,
    start: u16,
    #[serde(default)]
    ends: Vec<u16>,
    terminal_type: Option<i64>,
    #[serde(default)]
    fixed: Vec<(u16, i64)>,
    action: Option<i64>,
    #[serde(default)]
    families: Vec<u8>,
    row_major: Option<bool>,
    #[serde(default)]
    reverse_edges_at: Vec<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Island {
    story: u16,
    rows: Vec<String>,
}

pub(super) struct Rules {
    pub floors: Vec<Vec<Rogue6Construction>>,
    pub blindness: Rogue6Construction,
    pub portals: Vec<Rogue6Construction>,
    pub sunset: Vec<Vec<SunsetConstruction>>,
    pub distances: [Vec<Rule>; 6],
    pub blindness_distances: Vec<Rule>,
    pub counts: [Vec<Rule>; 5],
    pub sunset_types: [Vec<i64>; 3],
    pub initial_action_points: [i64; 6],
}

struct Grid {
    shape: (usize, usize),
    slots: Vec<u16>,
    edges: Vec<(u16, u16)>,
}

impl Grid {
    fn decode(rows: &[String], row_major: bool, reverse_edges_at: &[u16]) -> Option<Self> {
        let (w, h) = (rows.first()?.len(), rows.len());
        if w == 0 || w > 100 || h > 100 || rows.iter().any(|r| r.len() != w) {
            return None;
        }
        let mut grid = Self {
            shape: (w, h),
            slots: vec![],
            edges: vec![],
        };
        let cell = |x: usize, y: usize| rows.get(y)?.as_bytes().get(x).copied();
        for i in 0..(w * h) {
            let (x, y) = if row_major {
                (i % w, i / w)
            } else {
                (i / h, i % h)
            };
            let id = (x * 100 + y) as u16;
            let (right, down) = match cell(x, y)? {
                b'.' => continue,
                b'o' => (false, false),
                b'>' => (true, false),
                b'v' => (false, true),
                b'+' => (true, true),
                _ => return None,
            };
            grid.slots.push(id);
            let start = grid.edges.len();
            if right {
                if cell(x + 1, y)? == b'.' {
                    return None;
                }
                grid.edges.push((id, id + 100));
            }
            if down {
                if cell(x, y + 1)? == b'.' {
                    return None;
                }
                grid.edges.push((id, id + 1));
            }
            if !row_major ^ reverse_edges_at.contains(&id) {
                grid.edges[start..].reverse();
            }
        }
        if grid.slots.is_empty() || reverse_edges_at.iter().any(|&id| !grid.slots.contains(&id)) {
            return None;
        }
        Some(grid)
    }
}

impl Template {
    fn decode(self, portal: bool) -> Option<Rogue6Construction> {
        let grid = Grid::decode(
            &self.rows,
            self.row_major.unwrap_or(portal),
            &self.reverse_edges_at,
        )?;
        if self.id.is_empty()
            || !grid.slots.contains(&self.start)
            || self.ends.iter().any(|id| !grid.slots.contains(id))
            || self.fixed.iter().any(|(id, _)| !grid.slots.contains(id))
        {
            return None;
        }
        let terminal_type = match self.terminal_type {
            Some(kind) if !portal && !self.ends.is_empty() => kind,
            None if portal && self.ends.is_empty() && !self.families.is_empty() => VISIBLE_END,
            _ => return None,
        };
        Some(Rogue6Construction {
            id: self.id,
            grid_shape: grid.shape,
            start: self.start,
            terminals: self.ends,
            terminal_type,
            fixed: self.fixed,
            slots: grid.slots,
            edges: grid.edges,
            action: self.action,
            portal_families: self.families,
        })
    }
}

impl Source {
    fn decode(self) -> Option<Rules> {
        if self.scope != "explicit-custom-layouts"
            || self.floors.iter().any(Vec::is_empty)
            || self.sunset.iter().any(Vec::is_empty)
            || self.portals.is_empty()
            || self.initial_action_points.iter().any(|&ap| ap < 0)
            || self
                .distances
                .iter()
                .flatten()
                .chain(&self.blindness_distances)
                .any(|(_, lo, hi)| hi.is_some_and(|hi| *lo > hi))
            || self.counts.iter().flatten().any(|(_, lo, hi)| lo > hi)
        {
            return None;
        }
        let expand_ranges = |r: Vec<RawRange>| {
            r.into_iter()
                .map(|(k, a, b)| (k, a, b.unwrap_or(usize::MAX)))
                .collect::<Vec<_>>()
        };
        let floors = self
            .floors
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|t| t.decode(false))
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        let portals = self
            .portals
            .into_iter()
            .map(|t| t.decode(true))
            .collect::<Option<Vec<_>>>()?;
        let blindness = self.blindness.decode(false)?;
        let mut ids = BTreeSet::new();
        if floors
            .iter()
            .flatten()
            .chain(&portals)
            .chain([&blindness])
            .any(|t| !ids.insert(t.id.as_str()))
        {
            return None;
        }
        let sunset = self
            .sunset
            .into_iter()
            .enumerate()
            .map(|(i, group)| {
                group
                    .into_iter()
                    .map(|island| {
                        let grid = Grid::decode(&island.rows, false, &[])?;
                        (grid.slots.contains(&island.story)
                            && grid.slots.len() > self.sunset_types[i].len())
                        .then_some(SunsetConstruction {
                            story: island.story,
                            slots: grid.slots,
                            edges: grid.edges,
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Rules {
            floors,
            portals,
            blindness,
            sunset,
            counts: self.counts,
            distances: self.distances.map(expand_ranges),
            blindness_distances: expand_ranges(self.blindness_distances),
            sunset_types: self.sunset_types,
            initial_action_points: self.initial_action_points,
        })
    }
}

pub(super) fn rules() -> Option<&'static Rules> {
    static RULES: LazyLock<Option<Rules>> = LazyLock::new(|| {
        Source::deserialize(crate::rlv2::catalog::table("blackstreamMap"))
            .ok()?
            .decode()
    });
    RULES.as_ref()
}
