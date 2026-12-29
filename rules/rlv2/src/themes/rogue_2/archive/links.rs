use crate::buffs::View;
use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

#[derive(Default)]
pub(crate) struct Links {
    pub(super) relics: BTreeSet<String>,
    pub(super) relic_nodes: BTreeMap<String, Option<String>>,
}

pub(crate) fn for_package(pkg: &Package) -> Arc<Links> {
    pkg.cached_projection(|| {
        let mut links = Links::default();
        if let Some(detail) = pkg.rogue_detail("rogue_2") {
            let nodes = crate::development::theme_developments(pkg, "rogue_2");
            let mut unique = BTreeMap::new();
            for (id, node) in key_values(nodes) {
                if let Some(name) = node.nonempty_str("BuffName") {
                    unique
                        .entry(name)
                        .and_modify(|v| *v = None)
                        .or_insert(Some(id));
                }
            }
            for (id, item) in key_values(detail.list("Items")) {
                if crate::content::item_type_name(&item) != Some("RELIC") {
                    continue;
                }
                links.relics.insert(id.to_owned());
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
        links
    })
}

impl Links {
    pub(crate) fn relic_owned(&self, id: &str, unlocked: Option<&Value>) -> Option<bool> {
        self.relic_nodes.get(id).map(|node| {
            node.as_ref().is_some_and(|id| {
                View::new("rogue_2")
                    .with_unlocked(unlocked)
                    .has_development(id)
            })
        })
    }
}
