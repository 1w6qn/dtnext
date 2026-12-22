use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use dtnext_rules_core::prelude::*;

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
    RecruitTicket,
    RecruitFreeCandidate,
    BandVariant,
    DiceMutation,
    DiceVirtue,
    StartBuff,
}

impl PoolConfig {
    pub fn from_json(bytes: &[u8]) -> RuleResult<Self> {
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

    pub(super) fn from_catalogs(behavior: &Value, drops: &Value) -> RuleResult<Self> {
        let mut result=Self::from_json(&serde_json::to_vec(behavior)?)?;
        let drops=Self::from_json(&serde_json::to_vec(drops)?)?;
        let is_drop=|key:&PoolKind| matches!(key,PoolKind::ItemRelic|PoolKind::ItemTotem|PoolKind::ItemTicket
            |PoolKind::ItemTool|PoolKind::ItemVision|PoolKind::ItemFragment|PoolKind::RecruitTicket);
        RuleError::internal_if(result.0.values().any(|run|run.0.keys().any(is_drop)),
            "奖励池的候选权重只能写在 data/drop.json 的 rewardPoolOverrides")?;
        for (theme,run) in drops.0 {
            RuleError::internal_if(run.0.keys().any(|key|!is_drop(key)),
                "data/drop.json 的 rewardPoolOverrides 仅允许奖励池")?;
            result.0.entry(theme).or_default().0.extend(run.0);
        }
        Ok(result)
    }

    pub fn for_theme(&self, theme: &str) -> Option<&RunPoolConfig> {
        self.0.get(theme).filter(|run| !run.0.is_empty())
    }
}

impl RunPoolConfig {
    pub fn from_snapshot(theme: &str, snapshot: &serde_json::Value) -> RuleResult<Self> {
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

    pub(crate) fn validate(&self, theme: &str) -> RuleResult {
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
