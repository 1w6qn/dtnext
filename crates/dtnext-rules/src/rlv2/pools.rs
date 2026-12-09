//! 集成战略随机池的逐主题权重配置。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::RuleError;

#[derive(Default, Deserialize)]
#[serde(transparent)]
pub struct PoolConfig(BTreeMap<String, RunPoolConfig>);

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct RunPoolConfig(BTreeMap<PoolKind, BTreeMap<String, u8>>);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolKind {
    Scene,
    SceneChoice,
    StageNormal,
    StageElite,
    StageBoss,
    StageDuel,
    ItemRelic,
    ItemTotem,
    ItemTicket,
    ItemTool,
    ItemVision,
    ItemFragment,
    ItemBossRelic,
    RecruitTicket,
    RecruitFreeCandidate,
    BandVariant,
    DiceMutation,
    DiceVirtue,
    StartBuff,
}

impl PoolConfig {
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuleError> {
        let config: Self = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("集成战略池配置 JSON：{err}")))?;
        for (theme, run) in &config.0 {
            if !matches!(
                theme.as_str(),
                "rogue_1" | "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6"
            ) {
                return Err(RuleError::internal(format!(
                    "集成战略池配置包含未知主题：{theme}"
                )));
            }
            run.validate(theme)?;
        }
        Ok(config)
    }

    pub fn for_theme(&self, theme: &str) -> Option<&RunPoolConfig> {
        self.0.get(theme).filter(|run| !run.0.is_empty())
    }
}

impl RunPoolConfig {
    pub fn from_snapshot(theme: &str, snapshot: &serde_json::Value) -> Result<Self, RuleError> {
        let config = Self::deserialize(snapshot)
            .map_err(|err| RuleError::internal(format!("集成战略池配置快照：{err}")))?;
        config.validate(theme)?;
        Ok(config)
    }

    pub fn weight(&self, pool: PoolKind, id: &str) -> Option<u8> {
        self.0.get(&pool)?.get(id).copied()
    }

    pub fn has_pool(&self, pool: PoolKind) -> bool {
        self.0.contains_key(&pool)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn validate(&self, theme: &str) -> Result<(), RuleError> {
        for (pool, entries) in &self.0 {
            if entries.is_empty() {
                return Err(RuleError::internal(format!(
                    "集成战略池配置 {theme}/{pool:?} 不能为空"
                )));
            }
            if let Some(id) = entries.keys().find(|id| id.trim().is_empty()) {
                return Err(RuleError::internal(format!(
                    "集成战略池配置 {theme}/{pool:?} 包含空候选 ID（{id:?}）"
                )));
            }
            if let Some((id, weight)) = entries.iter().find(|(_, weight)| **weight > 100) {
                return Err(RuleError::internal(format!(
                    "集成战略池配置 {theme}/{pool:?}/{id} 权重须为 0..=100（当前 {weight}）"
                )));
            }
        }
        Ok(())
    }
}
