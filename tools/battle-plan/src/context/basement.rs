use super::{BattleContext, Condition, Source};
use crate::{Catalog, Entry};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Record;
use std::collections::BTreeSet;

impl Condition {
    fn npc_id(&self) -> Option<&str> {
        (self.source == Source::BasementNpc).then_some(self.id.as_str())
    }

    fn npc_group(&self) -> Result<&str> {
        if let [rune] = self.runes.as_slice()
            && rune.key == "level_hidden_group_enable"
            && let [key] = rune.blackboard.as_slice()
            && key.key == "key"
            && let Some(group) = key.value_str.as_deref()
        {
            return Ok(group);
        }
        bail!("unsupported_basement_npc_rune:{}", self.id)
    }
}

impl BattleContext {
    pub(super) fn order_basement_npcs(&mut self) -> Result<()> {
        if !self.conditions.iter().any(|c| c.npc_id().is_some()) {
            return Ok(());
        }
        self.conditions.sort_by(|a, b| a.npc_id().cmp(&b.npc_id()));
        let split = self.conditions.partition_point(|c| c.npc_id().is_none());
        let (others, npcs) = self.conditions.split_at(split);
        let mut groups = BTreeSet::new();
        for npc in npcs {
            ensure!(
                groups.insert(npc.npc_group()?),
                "duplicate_basement_npc_group:{}",
                npc.id
            );
        }
        for rune in others.iter().flat_map(|c| &c.runes) {
            if matches!(
                rune.key.as_str(),
                "level_hidden_group_enable" | "level_hidden_group_disable"
            ) && let Some(group) = rune
                .blackboard
                .iter()
                .find(|p| p.key.eq_ignore_ascii_case("key"))
                .and_then(|p| p.value_str.as_deref())
                && groups.contains(group)
            {
                bail!("conflicting_basement_npc_group:{group}");
            }
        }
        Ok(())
    }

    pub(crate) fn check_basement(
        &self,
        entry: &Entry,
        catalog: &Catalog,
        row: Record<'_>,
        bytes: &[u8],
    ) -> Result<()> {
        let mut npcs = self
            .conditions
            .iter()
            .filter(|c| c.npc_id().is_some())
            .peekable();
        if npcs.peek().is_none() {
            return Ok(());
        }
        let topic = entry
            .mode
            .as_ref()
            .filter(|m| m.kind == "SandboxV3BasementUpdateData")
            .and_then(|m| {
                m.path
                    .strip_prefix("sandbox_perm_table/Detail/SandboxV3TemplateData/")
            })
            .and_then(|p| p.split_once("/Value/BasementUpdateDatas/"))
            .map(|(topic, _)| topic)
            .context("basement_npc_outside_basement")?;
        let mut groups = BTreeSet::new();
        for action in row
            .records("Waves")
            .flat_map(|w| w.records("Fragments"))
            .flat_map(|f| f.records("Actions"))
            .filter(|a| {
                a.i64("ActionType") == Some(0)
                    && a.nonempty_str("Key").is_some()
                    && a.i64("Count").is_some_and(|n| n > 0)
            })
        {
            if let Some(group) = catalog.layout.flags(bytes, action)?.hidden {
                groups.insert(group);
            }
        }
        for npc in npcs {
            ensure!(
                npc.id.split_once('/').is_some_and(|(t, _)| t == topic),
                "basement_npc_topic_mismatch:{}",
                npc.id
            );
            ensure!(
                groups.contains(npc.npc_group()?),
                "basement_npc_group_absent:{}",
                npc.id
            );
        }
        Ok(())
    }
}
