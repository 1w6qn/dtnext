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
    pub(super) ordinary_choices: ChoiceScripts,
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
        let doc: Document = dtnext_json::from_slice(bytes)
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
            ordinary_choices: ChoiceScripts::decode(&doc.tables["sceneSelection"]["ordinaryChoices"])?,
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


/// Supplementary scene relations not present in the native tables. The script
/// cannot call a module or write JSON paths: all debits and grants use the normal
/// progression services on the candidate transaction.
type SceneRules = BTreeMap<String,std::sync::Arc<OrdinaryChoice>>;
pub(super) struct ChoiceScripts(BTreeMap<String,BTreeMap<String,SceneRules>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptFile { version: u32, rules: Vec<ScriptGroup> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptGroup {
    theme:String, choices:Vec<String>,
    #[serde(default)] scenes:Vec<String>,
    rule:OrdinaryChoice,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct OrdinaryChoice {
    #[serde(default)] visible_if: Vec<SceneVisibility>,
    #[serde(default)] requires: Vec<SceneCondition>,
    #[serde(default)] costs: Vec<SceneAmount>,
    fixed_grants: Option<Vec<ItemGrant>>,
    #[serde(default)] grants: Vec<ItemGrant>,
    #[serde(default)] branches: Vec<SceneBranch>,
    native_percent: Option<PercentBranch>,
}

#[derive(Deserialize)]
#[serde(tag="kind",rename_all="camelCase",rename_all_fields="camelCase",deny_unknown_fields)]
enum SceneVisibility {
    CompletedEnding { id:String },
    OutsidePreset { mode:String, numbered_prefix:String },
}
impl SceneVisibility {
    fn valid(&self)->bool { match self {
        Self::CompletedEnding{id}=>!id.is_empty(),
        Self::OutsidePreset{mode,numbered_prefix}=>!mode.is_empty() && !numbered_prefix.is_empty(),
    } }
    fn passes(&self,state:&mut PlayerState,current:&Value,theme:&str)->bool { match self {
        Self::CompletedEnding{id}=>super::common::cleared_normal_ending(state,theme,id),
        Self::OutsidePreset{mode,numbered_prefix}=>current["game"]["mode"].as_str()!=Some(mode.as_str())
            || current["game"]["predefined"].as_str().and_then(|p|p.strip_prefix(numbered_prefix.as_str()))
                .and_then(|suffix|suffix.parse::<u8>().ok()).is_none(),
    } }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum SceneCondition { Owns { id: String }, Available { amount: SceneAmount } }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneAmount { asset: SceneAsset, count: u32 }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum SceneAsset { Gold, Shield, Hope, Life, Reroll, Sanity, Vision, GridSteps, Consumable(String) }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemGrant { id: String, count: u32 }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneBranch {
    weight: u32,
    next: String,
    #[serde(default)] costs: Vec<SceneAmount>,
    #[serde(default)] requires: Vec<SceneCondition>,
    #[serde(default)] grants: Vec<ItemGrant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PercentBranch { from: String, success: String, failure: String }

pub(super) struct ChoiceResolution {
    pub(super) next: Option<String>,
    pub(super) fixed: Option<Vec<(String, i64)>>,
    pub(super) bonus: Vec<(String, i64)>,
    pub(super) price: super::economy::ResourceQuote,
    pub(super) has_local_cost: bool,
}

impl SceneAmount {
    fn add(&self, quote: &mut super::economy::ResourceQuote, detail: &Record<'_>) -> RuleResult {
        use super::economy::SpendKind;
        let kind = match &self.asset {
            SceneAsset::Gold => SpendKind::Gold,
            SceneAsset::Shield => SpendKind::Shield,
            SceneAsset::Hope => SpendKind::Hope { reduce_max:false },
            SceneAsset::Life => SpendKind::Hp { keep_one:true },
            SceneAsset::Reroll => SpendKind::Reroll,
            SceneAsset::Sanity => SpendKind::Sanity,
            SceneAsset::Vision => SpendKind::Vision,
            SceneAsset::GridSteps => SpendKind::GridSteps,
            SceneAsset::Consumable(id) => {
                RuleError::reject_if(detail.dict_record("Items",id).is_none(),"内容包缺少剧情消耗品")?;
                SpendKind::Consumable(id.clone())
            }
        };
        quote.add(kind,i64::from(self.count))
    }

    fn valid(&self) -> bool {
        self.count > 0 && !matches!(&self.asset, SceneAsset::Consumable(id) if id.is_empty())
    }
}
impl SceneCondition {
    fn valid(&self) -> bool {
        match self { Self::Owns { id } => !id.is_empty(), Self::Available { amount } => amount.valid() }
    }
    fn passes(&self, detail:&Record<'_>, current:&Value, player:&Value) -> bool {
        match self {
            Self::Owns { id } => detail.dict_record("Items",id).is_some() && (super::has_relic(current,id)
                || super::scrap::has_instance(current,id) || current["inventory"]["consumable"][id].as_i64().is_some_and(|v|v>0)),
            Self::Available { amount } => {
                let mut q=super::economy::ResourceQuote::default();
                amount.add(&mut q,detail).is_ok() && q.can_pay_parts(player,current)
            }
        }
    }
}
impl ChoiceScripts {
    fn decode(value:&Value) -> RuleResult<Self> {
        let file:ScriptFile=serde_json::from_value(value.clone())
            .map_err(|e|RuleError::internal(format!("普通场景规则：{e}")))?;
        RuleError::internal_if(file.version!=1,"未知的普通场景规则版本")?;
        let mut book=BTreeMap::<String,BTreeMap<String,SceneRules>>::new();
        for group in file.rules {
            let rule=group.rule;
            let valid_grant=|row:&ItemGrant| !row.id.is_empty() && row.count>0;
            RuleError::internal_if(super::runtime::profile::Topic::parse(&group.theme).is_none()
                || group.choices.is_empty() || !rule.visible_if.iter().all(SceneVisibility::valid) || !rule.requires.iter().all(SceneCondition::valid)
                || !rule.costs.iter().all(SceneAmount::valid)
                || !rule.fixed_grants.iter().flatten().all(valid_grant) || !rule.grants.iter().all(valid_grant)
                || rule.native_percent.as_ref().is_some_and(|b|b.from.is_empty() || b.success.is_empty() || b.failure.is_empty() || b.success==b.failure || !rule.branches.is_empty())
                || !rule.branches.iter().all(|b|b.weight>0 && !b.next.is_empty() && b.requires.iter().all(SceneCondition::valid)
                   && b.costs.iter().all(SceneAmount::valid) && b.grants.iter().all(valid_grant))
                || rule.branches.iter().try_fold(0u32,|sum,b|sum.checked_add(b.weight)).is_none(),"普通场景规则参数无效")?;
            let rule=std::sync::Arc::new(rule);
            let index=book.entry(group.theme).or_default();
            let global=group.scenes.is_empty();
            RuleError::internal_if(group.scenes.iter().any(String::is_empty),"普通剧情缺少场景编号")?;
            for id in group.choices {
                RuleError::internal_if(id.is_empty(),"普通剧情缺少选项编号")?;
                let slots=index.entry(id).or_default();
                RuleError::internal_if(slots.contains_key("") || global && !slots.is_empty(),"普通剧情选项的适用范围重叠")?;
                if global { slots.insert(String::new(),rule.clone()); } else {
                    for scene in &group.scenes {
                        RuleError::internal_if(slots.insert(scene.clone(),rule.clone()).is_some(),"普通剧情选项的场景重复")?;
                    }
                }
            }
        }
        Ok(Self(book))
    }

    pub(super) fn project(&self,state:&mut PlayerState,pkg:&Package,detail:&Record<'_>,current:&Value,player:&Value,scene:&mut Value) {
        let Some(theme)=current["game"]["theme"].as_str() else {return};
        let Some(id)=scene["id"].as_str() else {return};
        let Some(choices)=scene["choices"].as_object() else {return};
        let decisions:Vec<_>=choices.iter().filter_map(|(choice,enabled)| {
            let script=self.get(theme,id,choice)?;
            let visible=script.visible_if.iter().all(|r|r.passes(state,current,theme));
            let allowed=visible && *enabled!=0 && script.available(pkg,detail,current,player,choice);
            (!allowed).then(||(choice.to_owned(),visible))
        }).collect();
        for (choice,visible) in decisions {
            if visible {
                scene["choices"][&choice]=json!(0);
            } else {
                for field in ["choices","choiceAdditional"] {
                    if let Some(entries)=scene[field].as_object_mut() { entries.remove(&choice); }
                }
            }
        }
    }

    pub(super) fn get(&self,theme:&str,scene:&str,id:&str)->Option<&OrdinaryChoice> {
        let slots=self.0.get(theme)?.get(id)?;
        Some(slots.get(scene).or_else(||slots.get(""))?.as_ref())
    }
}

impl OrdinaryChoice {
    pub(super) fn includes_destination(&self,id:&str)->bool {
        self.branches.iter().any(|b|b.next==id) || self.native_percent.as_ref().is_some_and(|b|b.success==id || b.failure==id)
    }

    fn quote(&self, detail:&Record<'_>) -> RuleResult<super::economy::ResourceQuote> {
        let mut q=super::economy::ResourceQuote::default();
        for entry in &self.costs { entry.add(&mut q,detail)?; }
        Ok(q)
    }

    pub(super) fn available(&self, pkg:&Package, detail:&Record<'_>,current:&Value,player:&Value,choice:&str) -> bool {
        let theme=current["game"]["theme"].as_str().unwrap_or_default();
        self.native_percent.as_ref().is_none_or(|b|super::scene::bound_percent(pkg,theme,choice).is_some()
            && [&b.from,&b.success,&b.failure].into_iter().all(|id|detail.dict_record("ChoiceScenes",id).is_some()))
            && self.fixed_grants.iter().flatten().chain(&self.grants).all(|g|detail.dict_record("Items",&g.id).is_some())
            && self.requires.iter().all(|c|c.passes(detail,current,player))
            && self.quote(detail).is_ok_and(|q|q.can_pay_parts(player,current))
            && (self.branches.is_empty() || self.branches.iter().any(|b|
                b.requires.iter().all(|c|c.passes(detail,current,player)))
                && self.branches.iter().filter(|b|b.requires.iter().all(|c|c.passes(detail,current,player)))
                    .all(|b|detail.dict_record("ChoiceScenes",&b.next).is_some() && b.grants.iter().all(|g|detail.dict_record("Items",&g.id).is_some())
                        && self.quote(detail).is_ok_and(|mut q|b.costs.iter().all(|c|c.add(&mut q,detail).is_ok()) && q.can_pay_parts(player,current))))
    }

    pub(super) fn resolve(&self, pkg:&Package, detail:&Record<'_>,current:&Value,player:&Value,choice:&str,scene:&str,seed:u64) -> RuleResult<ChoiceResolution> {
        RuleError::reject_if(!self.available(pkg,detail,current,player,choice),"剧情条件或费用不满足")?;
        let grants=|items:&[ItemGrant]|->RuleResult<Vec<(String,i64)>>{
            items.iter().map(|r| {
                RuleError::reject_if(detail.dict_record("Items",&r.id).is_none(),"内容包缺少剧情奖励")?;
                Ok((r.id.clone(),i64::from(r.count)))
            }).collect()
        };
        let fixed=self.fixed_grants.as_deref().map(grants).transpose()?;
        let mut plan=ChoiceResolution{next:None,fixed,bonus:grants(&self.grants)?,price:self.quote(detail)?,has_local_cost:!self.costs.is_empty()};
        if let Some(branch)=&self.native_percent {
            RuleError::reject_if(branch.from!=scene
                || detail.dict_record("ChoiceScenes",&branch.success).is_none() || detail.dict_record("ChoiceScenes",&branch.failure).is_none(),
                "原包中的概率剧情阶段或后继不符")?;
            let chance=super::scene::bound_percent(pkg,current["game"]["theme"].as_str().unwrap_or_default(),choice).or_bad_request("原包没有唯一可解析的成功概率")?;
            let roll=super::random::rng_below(&mut dtnext_rules_core::random::SeededRng::new(seed),100);
            plan.next=Some((if roll<chance {&branch.success} else {&branch.failure}).clone());
        } else if !self.branches.is_empty() {
            let choices:Vec<_>=self.branches.iter().filter(|b|b.requires.iter().all(|c|c.passes(detail,current,player))).collect();
            // Missing original content cannot turn a partial local pool into an apparently valid weighted draw.
            RuleError::reject_if(choices.iter().any(|b|detail.dict_record("ChoiceScenes",&b.next).is_none()
                || b.grants.iter().any(|g|detail.dict_record("Items",&g.id).is_none())), "内容包缺少剧情分支或奖励")?;
            let total:usize=choices.iter().map(|b| b.weight as usize).sum();
            let roll=super::random::rng_below(&mut dtnext_rules_core::random::SeededRng::new(seed),total);
            let selected=choices.into_iter().scan(0usize,|sum,b|{*sum+=b.weight as usize;Some((*sum,b))})
                .find(|(sum,_)|roll<*sum).map(|(_,b)|b).or_internal("没有可执行的剧情分支")?;
            plan.next=Some(selected.next.clone());
            for cost in &selected.costs { cost.add(&mut plan.price,detail)?; }
            plan.has_local_cost |= !selected.costs.is_empty();
            plan.bonus.extend(grants(&selected.grants)?);
        }
        Ok(plan)
    }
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
        VirtueRelic,
        VirtueChallengeRelic,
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

        pub fn members(&self, pool: PoolKind) -> impl Iterator<Item=&str> {
            self.0.get(&pool).into_iter().flat_map(|rows|rows.iter())
                .filter(|(_,weight)| **weight > 0).map(|(id,_)|id.as_str())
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
