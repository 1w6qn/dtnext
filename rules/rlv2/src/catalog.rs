use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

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
    custom_inputs: CustomInputs,
    pub(super) columns: super::map::ColumnMaps,
    pub(super) investigation: super::map::InvestigationRoutes,
    pub(super) rogue_6_map: super::map::rogue_6::LayoutRules,
    pub(super) chests: super::battle::ChestRules,
    pub(super) difficulty: super::difficulty_effects::LocalTables,
    pub(super) agent_menus: super::rogue_5_copper::agent::Menus,
    pub(super) shelf: super::shop::ShelfRules,
    pub(super) hiring: super::mercenary::HiringTerms,
    pub(super) bank: super::trader::BankTerms,
    pub(super) observations: super::rogue_4_weights::Observations,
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
    pub fn parse(bytes: &[u8]) -> RuleResult<Self> {
        let doc: Document = serde_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("data/rlv2.json: {err}")))?;
        if doc.schema_version != 1 {
            return Err(RuleError::internal(format!(
                "不支持的 RLV2 数据版本 {}",
                doc.schema_version
            )));
        }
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
            if !doc.tables.contains_key(key) {
                return Err(RuleError::internal(format!("data/rlv2.json 缺少 {key}")));
            }
        }
        Self::validate_misc(&doc.tables)?;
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
        let columns = super::map::decode_columns(&doc.tables["columnMaps"])?;
        let rogue_6_map = super::map::rogue_6::decode_layout(&doc.tables["rogue_6.map"])
            .or_internal("黑流树海自定义地图配置无效")?;
        Ok(Self {
            custom_enabled: doc.custom.enabled,
            custom_inputs: CustomInputs {
                maps: MapConfig::decode(&doc.custom.maps, &columns, &rogue_6_map)?,
                pools: PoolConfig::from_json(&serde_json::to_vec(&doc.custom.pools)?)?,
            },
            columns,
            investigation: super::map::decode_investigation(&doc.tables["rogue_3.investigationMap"])?,
            rogue_6_map,
            chests: super::battle::decode_chests(&doc.tables["battleChests"])?,
            difficulty: super::difficulty_effects::parse_tables(&doc.tables["localDifficultyRunes"], &doc.tables["rogue_2.localDifficultyCursePool"])?,
            agent_menus: super::rogue_5_copper::agent::decode_agent_menus(&doc.tables["rogue_5.agentMenus"])?,
            shelf: super::shop::decode_shelf(&doc.tables["merchantShelf"])?,
            hiring: super::mercenary::decode_hiring(&doc.tables["rogue_6.hiring"])?,
            bank: super::trader::decode_bank(&doc.tables["bankTerms"])?,
            observations: super::rogue_4_weights::decode_observations(&doc.tables["rogue_4.observedPools"])?,
            buffs,
            tables: doc.tables,
        })
    }

    pub fn custom_inputs(&self) -> &CustomInputs {
        &self.custom_inputs
    }

    fn validate_misc(tables: &BTreeMap<String, Value>) -> RuleResult {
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
        RuleError::internal_if(!fields(&tables["themeMenus"],ids),"data/rlv2.json 的场景菜单无效")?;
        let routing=&tables["sceneSelection"];
        RuleError::internal_if(!fields(&routing["eventBattles"],ids) ||
            !routing["customFamilyChoiceCap"].as_u64().is_some_and(|n|n>0 && usize::try_from(n).is_ok()),
            "data/rlv2.json 的事件作战绑定或自定义菜单上限无效")?;
        let surprise = &tables["rogue_6.surprise"];
        RuleError::internal_if(
            !surprise["oneIn"]
                .as_u64()
                .is_some_and(|n| n > 0 && usize::try_from(n).is_ok())
                || !fields(&surprise["branches"], ids),
            "data/rlv2.json 的小八界概率或分支无效",
        )?;
        let opening = &tables["rogue_1.opening"];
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
        let support = &tables["openingSupport"];
        RuleError::internal_if(support.as_object().is_none_or(|m| m.len() != 1)
            || support["offerCount"].as_u64().and_then(|n| usize::try_from(n).ok()).is_none_or(|n| n == 0),
            "data/rlv2.json: openingSupport.offerCount 需要为正整数")?;
        let copper = &tables["rogue_5.localDifficultyCopper"];
        RuleError::internal_if(
            !copper["wrathFloors"].as_array().is_some_and(|groups| {
                groups.len() == 2 && groups.iter().all(|group| group.as_array().is_some_and(|floors| {
                    floors.iter().all(|floor| floor.as_i64().is_some())
                }))
            }) || !fields(&copper["gildChance"], |rate| rate.as_f64().is_some()),
            "data/rlv2.json 的岁时楼层或通宝鎏金概率无效",
        )?;
        let weather = &tables["rogue_6.localDifficultyWeatherByPhase"];
        RuleError::internal_if(
            ["early", "middle", "late"].into_iter().any(|phase| {
                !(0usize..6).all(|floor| weather[phase].get(floor).and_then(Value::as_f64).is_some())
            }),
            "data/rlv2.json 的理念各阶段楼层概率缺失或无效",
        )?;
        let shop = &tables["rogue_5.shopRefresh"];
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

pub(super) fn loaded(pkg: &Package) -> RuleResult<&Catalog> {
    pkg.rule_input::<Catalog>().or_internal("该内容包未装配 data/rlv2.json")
}


#[derive(Clone, Copy)]
pub(super) struct SceneMenus<'a>(&'a Value);

impl SceneMenus<'_> {
    pub(super) fn get(self, scene: &str) -> Option<Vec<String>> {
        self.0.get(scene)?.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect()
    }
}

impl Catalog {
    pub(super) fn menus(&self) -> SceneMenus<'_> { SceneMenus(self.table("themeMenus")) }

    pub(super) fn table(&self, key: &str) -> &Value { &self.tables[key] }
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
            let config: Self = serde_json::from_slice(bytes)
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
