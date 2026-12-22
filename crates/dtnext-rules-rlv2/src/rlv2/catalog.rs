use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::OnceLock};

use super::{buffs::Rule, map::MapConfig, pools::PoolConfig};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    custom: Custom,
    buffs: Vec<Rule>,
    tables: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Custom {
    enabled: bool,
    maps: Value,
    pools: Value,
}

pub struct CustomInputs {
    pub maps: MapConfig,
    pub pools: PoolConfig,
}

pub struct Catalog {
    pub custom_enabled: bool,
    profile: Custom,
    custom_inputs: OnceLock<RuleResult<CustomInputs>>,
    pub(super) buffs: BTreeMap<(String, String, String), Vec<Rule>>,
    tables: BTreeMap<String, Value>,
}

fn validate_numeric_reward_rule(rule: &Rule) -> RuleResult {
    let probability = match (rule.theme.as_str(), rule.buff.key.as_str()) {
        ("rogue_2", "rogue_2.geneChance" | "rogue_2.geneGroupChance" | "rogue_2.driftCacheChance") => true,
        ("rogue_3", "base_totem_choices") => false,
        _ => return Ok(()),
    };
    let mut rows=rule.buff.entries.iter().filter(|(key,_,_)|key=="value");
    let valid=rows.next().is_some_and(|(_, num, label)| {
        label.is_none() && num.is_some_and(|v|v.is_finite() && if probability {
            (0.0..=1.0).contains(&v)
        } else {
            v>=1.0 && v.fract()==0.0 && v<usize::MAX as f64
        })
    }) && rows.next().is_none();
    RuleError::internal_if(!valid, &format!("data/rlv2.json 的 {} 奖励参数超出有效范围",rule.buff.key))
}

impl Catalog {
    fn parse(bytes: &[u8]) -> RuleResult<Self> {
        let doc: Document = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("data/rlv2.json: {err}")))?;
        if doc.schema_version != 1 {
            return Err(RuleError::internal(format!(
                "不支持的 RLV2 数据版本 {}",
                doc.schema_version
            )));
        }
        let mut buffs = BTreeMap::<_, Vec<Rule>>::new();
        for rule in doc.buffs {
            rule.validate()?;
            validate_numeric_reward_rule(&rule)?;
            let rules = buffs
                .entry((
                    rule.theme.clone(),
                    rule.phase.clone(),
                    rule.buff.key.clone(),
                ))
                .or_default();
            if rules.iter().any(|other| {
                other.stack != rule.stack
                    || other.trigger == rule.trigger
                        && other.scope == rule.scope
                        && other.content_hash == rule.content_hash
            }) {
                return Err(RuleError::internal(format!(
                    "重复来源或不一致的叠加规则：{}/{}/{}",
                    rule.theme, rule.phase, rule.buff.key
                )));
            }
            rules.push(rule);
        }
        Ok(Self {
            custom_enabled: doc.custom.enabled,
            profile: doc.custom,
            custom_inputs: OnceLock::new(),
            buffs,
            tables: doc.tables,
        })
    }

    pub fn custom_inputs(&self) -> RuleResult<&CustomInputs> {
        self.custom_inputs
            .get_or_init(|| {
                Ok(CustomInputs {
                    maps: MapConfig::from_json(&serde_json::to_vec(&self.profile.maps)?)?,
                    pools: PoolConfig::from_json(&serde_json::to_vec(&self.profile.pools)?)?,
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn validate_misc(&self) -> RuleResult {
        fn ids(row: &Value) -> bool {
            row.as_array().is_some_and(|items| {
                !items.is_empty()
                    && items
                        .iter()
                        .all(|id| id.as_str().is_some_and(|s| !s.is_empty()))
                    && items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        == items.len()
            })
        }
        fn fields(row: &Value, accept: impl Fn(&Value) -> bool) -> bool {
            row.as_object().is_some_and(|items| {
                !items.is_empty() && items.iter().all(|(key, v)| !key.is_empty() && accept(v))
            })
        }
        RuleError::internal_if(!fields(&self.tables["themeMenus"],ids),"data/rlv2.json 的场景菜单无效")?;
        let routing=&self.tables["sceneSelection"];
        RuleError::internal_if(!fields(&routing["eventBattles"],ids) ||
            !routing["customFamilyChoiceCap"].as_u64().is_some_and(|n|n>0 && usize::try_from(n).is_ok()),
            "data/rlv2.json 的事件作战绑定或自定义菜单上限无效")?;
        let surprise = &self.tables["rogue_6.surprise"];
        RuleError::internal_if(
            !surprise["oneIn"]
                .as_u64()
                .is_some_and(|n| n > 0 && usize::try_from(n).is_ok())
                || !fields(&surprise["branches"], ids),
            "data/rlv2.json 的小八界概率或分支无效",
        )?;
        let opening = &self.tables["rogue_1.opening"];
        RuleError::internal_if(
            !opening["positiveRarities"]
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v.as_u64().is_some()))
                || !fields(&opening["monthly"], |v| {
                    v.as_str().is_some_and(|s| !s.is_empty())
                })
                || !fields(&opening["predefinedTeams"], ids)
                || !opening["baseIncidentWeight"]
                    .as_u64()
                    .is_some_and(|n| n > 0 && usize::try_from(n).is_ok())
                || !fields(&opening["enhancedWeights"], |v| {
                    v.as_u64()
                        .is_some_and(|n| n > 0 && usize::try_from(n).is_ok())
                }),
            "data/rlv2.json 的古堡开局或事件配置无效",
        )?;
        let shop = &self.tables["rogue_5.shopRefresh"];
        RuleError::internal_if(
            !shop["fees"].as_array().is_some_and(|fees| {
                !fees.is_empty() && fees.iter().all(|v| v.as_i64().is_some_and(|n| n >= 0))
            }) || !shop["merchantSurcharge"].as_i64().is_some_and(|n| n >= 0),
            "data/rlv2.json 的界园刷新配置无效",
        )
    }

    pub fn inspect(&self) -> Value {
        json!({"schemaVersion":1,"buffEffects":self.buffs.len(),"buffRules":self.buffs.values().map(Vec::len).sum::<usize>(),"tables":self.tables.keys().collect::<Vec<_>>(),
            "customEnabled":self.custom_enabled})
    }
}

// The service validates the one file before it opens an account or starts listening.
// Other consumers only load it if they actually use the RLV2 rules.
fn parsed() -> RuleResult<&'static Catalog> {
    static RULES: OnceLock<RuleResult<Catalog>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            let bytes = dtnext_data::resources::rlv2_catalog_bytes()
                .map_err(|e| RuleError::internal(format!("{e:#}")))?;
            Catalog::parse(&bytes)
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub fn load() -> RuleResult<&'static Catalog> {
    let catalog = parsed()?;
    for key in [
        "rogue_6.map",
        "columnMaps",
        "rogue_3.investigationMap",
        "rogue_6.surprise",
        "localDifficultyRunes",
        "rogue_2.localDifficultyCursePool",
        "rogue_6.localDifficultyWeatherByPhase",
        "rogue_4.localDifficultyEra",
        "openingSupport",
        "rogue_4.observedPools",
        "merchantShelf",
        "rogue_6.hiring",
        "bankTerms",
        "rogue_5.shopRefresh",
        "rogue_5.localDifficultyCopper",
        "rogue_1.opening",
        "themeMenus",
        "sceneSelection",
        "battleChests",
        "rogue_5.agentMenus",
    ] {
        if !catalog.tables.contains_key(key) {
            return Err(RuleError::internal(format!("data/rlv2.json 缺少 {key}")));
        }
    }
    catalog.validate_misc()?;
    super::map::validate_catalog()?;
    super::battle::validate_catalog()?;
    super::difficulty_effects::validate_catalog()?;
    super::rogue_5_copper::agent::validate_catalog()?;
    super::shop::validate_catalog()?;
    catalog.custom_inputs()?;
    Ok(catalog)
}

pub(super) fn active() -> &'static Catalog {
    parsed().expect("必须先校验同一份 data/rlv2.json，再进入集成战略规则")
}

/// Explicit local menu membership only. Ownership, cost and conditional
/// actions continue to be evaluated by the current package and run.
pub(super) fn menu(scene:&str)->Option<Vec<String>> {
    table("themeMenus").get(scene)?.as_array()?.iter().map(|v|v.as_str().map(str::to_owned)).collect()
}

pub(super) fn try_table(key: &str) -> RuleResult<&'static Value> {
    parsed()?.tables.get(key)
        .ok_or_else(|| RuleError::internal(format!("data/rlv2.json 缺少集成战略数据 {key}")))
}

pub(super) fn table(key: &str) -> &'static Value {
    active()
        .tables
        .get(key)
        .unwrap_or_else(|| panic!("data/rlv2.json 缺少已声明的集成战略数据 {key}"))
}

pub mod pools {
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
}
