use crate::rlv2::{buffs::View, content::RogueTables};
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::prelude::*;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(in crate::rlv2) struct Links {
    relic_nodes: BTreeMap<String, Option<String>>,
    band_families: BTreeMap<String, Vec<(i64, String, String)>>,
}

pub(in crate::rlv2) fn for_package(pkg: &Package) -> Arc<Links> {
    pkg.cached_projection(|| {
        let mut links = Links::default();
        if let (Some(detail), Some(nodes)) = (
            pkg.rogue_detail("rogue_2"),
            super::theme_developments(pkg, "rogue_2"),
        ) {
            let mut unique = BTreeMap::new();
            for (id, node) in key_values(Some(nodes)) {
                if let Some(name) = node.nonempty_str("BuffName") {
                    unique
                        .entry(name)
                        .and_modify(|v| *v = None)
                        .or_insert(Some(id));
                }
            }
            for (id, item) in key_values(detail.list("Items")) {
                let Some(name) = item
                    .str("UnlockCondDesc")
                    .and_then(|v| v.strip_prefix("认知塑造中解锁【"))
                    .and_then(|v| v.strip_suffix('】'))
                else {
                    continue;
                };
                links.relic_nodes.insert(
                    id.to_owned(),
                    unique.get(name).copied().flatten().map(str::to_owned),
                );
            }
        }
        let theme = "rogue_4";
        let (Some(detail), Some(nodes)) = (
            pkg.rogue_detail(theme),
            super::theme_developments(pkg, theme),
        ) else {
            return links;
        };
        let items: BTreeMap<_, _> = key_values(detail.list("Items")).collect();
        let mut families: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for (id, row) in key_values(detail.list("BandRef")) {
            let Some(root) = row.nonempty_str("NormalBandId") else {
                continue;
            };
            if row.str("ItemId") != Some(id) {
                continue;
            }
            families
                .entry(root)
                .or_default()
                .push((row.i64_or_zero("BandLevel"), id));
        }
        for (base, mut refs) in families {
            if refs.len() < 2 {
                continue;
            }
            refs.sort_unstable();
            if refs.first() != Some(&(0, base)) {
                continue;
            }
            let Some(name) = items.get(base).and_then(|r| r.nonempty_str("Name")) else {
                continue;
            };
            let mut upgrades = Vec::new();
            for (level, id) in refs.iter().copied().skip(1) {
                let item = items.get(id);
                if item.and_then(|r| r.str("Name")) != Some(name)
                    || item.and_then(|r| r.str("UnlockCondDesc")) != Some("历史重构中解锁")
                {
                    break;
                }
                let Some(usage) = item.and_then(|r| r.nonempty_str("Usage")) else {
                    break;
                };
                let mut candidates = key_values(Some(nodes))
                    .filter(|(_, node)| node.i64_or_zero("TokenCost") > 0)
                    .filter(|(_, node)| {
                        strings(node.list("RawDesc")).any(|text| {
                            text.strip_prefix(name)
                                .filter(|part| !part.is_empty())
                                .is_some_and(|part| {
                                    usage.contains(part)
                                        && refs.iter().filter(|(rank, _)| *rank < level).all(
                                            |(_, older)| {
                                                items
                                                    .get(older)
                                                    .and_then(|r| r.str("Usage"))
                                                    .is_some_and(|s| !s.contains(part))
                                            },
                                        )
                                })
                        })
                    })
                    .map(|(node, _)| node);
                if let (Some(node), None) = (candidates.next(), candidates.next()) {
                    upgrades.push((level, id.to_owned(), node.to_owned()));
                } else {
                    break;
                }
            }
            if upgrades.len() + 1 == refs.len() {
                links.band_families.insert(base.to_owned(), upgrades);
            }
        }
        links
    })
}

impl Links {
    pub(in crate::rlv2) fn relic_owned(&self, id: &str, unlocked: Option<&Value>) -> Option<bool> {
        self.relic_nodes.get(id).map(|node| {
            node.as_ref().is_some_and(|id| {
                View::new("rogue_2")
                    .with_unlocked(unlocked)
                    .has_development(id)
            })
        })
    }

    pub(in crate::rlv2) fn bands(
        &self,
        theme: &str,
        mode: &str,
        choices: &[String],
        unlocked: Option<&Value>,
    ) -> BTreeMap<String, Option<String>> {
        let mut result = BTreeMap::new();
        if theme != "rogue_4" || mode != "NORMAL" {
            return result;
        }
        let view = View::new(theme).with_unlocked(unlocked);
        for (base, variants) in &self.band_families {
            if !choices.contains(base) {
                continue;
            }
            let mut selected = base;
            for (_, band, node) in variants {
                if choices.contains(band) {
                    result.insert(band.clone(), None);
                    if view.has_development(node) {
                        selected = band;
                    }
                }
            }
            result.insert(base.clone(), Some(selected.clone()));
        }
        result
    }
}
