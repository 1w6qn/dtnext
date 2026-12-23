use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::RLV2_TABLE;

/// Native ModuleTypes determine composition. The set belongs to one immutable package;
/// public module state is different, e.g. CANDLE uses ticket/operator state rather
/// than requiring a fictitious current.module.candle object.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::rlv2) enum Mechanism { SanCheck=1, Dice=2, Chaos=3, TotemBuff=4, Vision=5, Fragment=6, Disaster=7, NodeUpgrade=8, Copper=9, Wrath=10, Candle=11, Sky=12, GridZone=13, Weather=14, Scrap=15 }
impl Mechanism {
    const ALL:[Self;15]=[Self::SanCheck, Self::Dice, Self::Chaos, Self::TotemBuff, Self::Vision, Self::Fragment, Self::Disaster, Self::NodeUpgrade, Self::Copper, Self::Wrath, Self::Candle, Self::Sky, Self::GridZone, Self::Weather, Self::Scrap];
    const fn field(self)->&'static str { match self { Self::SanCheck=>"SanCheck", Self::Dice=>"Dice", Self::Chaos=>"Chaos", Self::TotemBuff=>"TotemBuff", Self::Vision=>"Vision", Self::Fragment=>"Fragment", Self::Disaster=>"Disaster", Self::NodeUpgrade=>"NodeUpgrade", Self::Copper=>"Copper", Self::Wrath=>"Wrath", Self::Candle=>"Candle", Self::Sky=>"Sky", Self::GridZone=>"GridZone", Self::Weather=>"Weather", Self::Scrap=>"Scrap" } }
    fn from_id(id:i64)->Option<Self>{Self::ALL.into_iter().find(|k|*k as i64==id)}
    fn mask(self)->u16{1u16<<(self as u8)}
}
#[derive(Default)]
struct ModuleSets(std::collections::BTreeMap<String,Result<u16,String>>);
fn declared(row:Option<Record<'_>>)->Result<Option<u16>,String>{
    let Some(row)=row else{return Ok(None)};
    let Some(kinds)=row.list("ModuleTypes") else{return Ok(None)};
    let mut mask=0;for i in 0..kinds.len(){let id=kinds.i64(i).ok_or_else(||format!("ModuleTypes[{i}] 不是原生整数"))?;
       if id==0{continue}
       let k=Mechanism::from_id(id).ok_or_else(||format!("不支持的 ModuleType {id}"))?;
       if mask&k.mask()!=0{return Err(format!("重复的 ModuleType {id}"))}mask|=k.mask();
    }Ok(Some(mask))
}
fn module_sets(pkg:&Package)->std::sync::Arc<ModuleSets>{
    pkg.cached_projection(||{
        let mut all=ModuleSets::default();for id in pkg.keys(RLV2_TABLE,"Topics").unwrap_or_default(){
            let topic=pkg.record(RLV2_TABLE,"Topics",&id);let doc=pkg.record(RLV2_TABLE,"Modules",&id);
            let parsed=(||{let a=declared(topic)?;let b=declared(doc)?;
                let mask=match(a,b){(Some(x),Some(y)) if x!=y=>return Err("Topics 与 Modules 的 ModuleTypes 不一致".into()),
                    (Some(x),_)|(_,Some(x))=>x,
                    // Old schemas without a declaration are inferred from their own native tables only.
                    (None,None)=>Mechanism::ALL.into_iter().filter(|k|doc.and_then(|v|v.table(k.field())).is_some()).fold(0,|mask,k|mask|k.mask())};
                for m in Mechanism::ALL{if mask&m.mask()!=0 && doc.and_then(|d|d.table(m.field())).is_none(){return Err(format!("模块 {} 缺少本版本配置",m.field()));}}
                Ok(mask)})();all.0.insert(id,parsed);
        }all
    })
}
#[derive(Clone, Copy)]
pub(in crate::rlv2) struct ModuleCatalog<'p>{ mask:u16, native:Option<Record<'p>> }
impl<'p> ModuleCatalog<'p>{
    pub(in crate::rlv2) fn load(pkg:&'p Package,theme:&str)->RuleResult<Self>{
        let masks=module_sets(pkg);
        let mask=match masks.0.get(theme){Some(Ok(mask))=>*mask,Some(Err(why))=>return Err(RuleError::bad_request(format!("{theme}: {why}"))),None=>return Err(RuleError::bad_request(format!("未声明的探索主题 {theme}")))};
        Ok(Self{mask,native:pkg.record(RLV2_TABLE,"Modules",theme)})
    }
    pub(in crate::rlv2) fn config(self,kind:Mechanism)->Option<Record<'p>>{
        if self.mask&kind.mask()==0{return None}self.native?.table(kind.field())
    }
    // The existing data-defined difficulty hooks name modules by their native fields.
    pub(in crate::rlv2) fn table(self,name:&str)->Option<Record<'p>>{
        self.config(Mechanism::ALL.into_iter().find(|k|k.field()==name)?)
    }
}

pub(super) trait RogueTables {
    fn rogue_root(&self) -> Option<Record<'_>>;
    fn rogue_topic(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_detail(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_module(&self, theme: &str) -> Option<ModuleCatalog<'_>>;
}

impl RogueTables for Package {
    fn rogue_root(&self) -> Option<Record<'_>> {
        self.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
    }

    fn rogue_topic(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Topics", theme)
    }

    fn rogue_detail(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Details", theme)
    }

    fn rogue_module(&self, theme: &str) -> Option<ModuleCatalog<'_>> {
        ModuleCatalog::load(self, theme).ok()
    }
}

// 内容包顺序决定随机抽取时的下标。
pub(super) fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    detail.records("Stages")
        .filter_map(|row| row.str("Key"))
        .filter(|key| key.starts_with(prefix))
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug)]
pub(super) struct RelicBuff {
    pub(super) key: String,
    pub(super) entries: Vec<(String, Option<f64>, Option<String>)>,
}


#[derive(serde::Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct BuffDocument {
    key: String,
    blackboard: Vec<BuffParameter>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct BuffParameter {
    key: String,
    value: Option<f64>,
    value_str: Option<String>,
}

impl<'de> serde::Deserialize<'de> for RelicBuff {
    fn deserialize<D:serde::Deserializer<'de>>(reader:D) -> Result<Self,D::Error> {
        let row=<BuffDocument as serde::Deserialize>::deserialize(reader)?;
        let buff=Self { key:row.key, entries:row.blackboard.into_iter().map(|b|(b.key,b.value,b.value_str)).collect() };
        if buff.key.is_empty() || buff.entries.iter().any(|(k,n,t)| k.is_empty()
            || n.is_some_and(|n|!n.is_finite()) || n.is_none() && t.is_none()) {
            return Err(serde::de::Error::custom("Buff key/blackboard 无效"));
        }
        Ok(buff)
    }
}
impl RelicBuff {
    pub(super) fn scalar(key:&str, param:&str, value:f64) -> Self {
        Self { key:key.to_owned(), entries:vec![(param.to_owned(),Some(value),None)] }
    }

    pub(super) fn label(key:&str, param:&str, text:&str) -> Self {
        Self { key:key.to_owned(), entries:vec![(param.to_owned(),None,Some(text.to_owned()))] }
    }
    pub(super) fn into_rune(self) -> Value {
        self.into_theme_rune("")
    }

    pub(super) fn into_theme_rune(self, theme: &str) -> Value {
        let blackboard: Vec<_> = self.entries.into_iter().map(|(key, value, text)| {
            match (value,text) {
                (Some(value),None) if theme == "rogue_1" => json!({"key":key,"value":value}),
                (Some(value),text) => json!({"key":key,"value":value,"valueStr":text}),
                (None,text) => json!({"key":key,"value":0,"valueStr":text}),
            }
        }).collect();
        json!({"key":self.key,"blackboard":blackboard})
    }

    pub(super) fn num(&self, key: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, num, _)| *num)
    }

    pub(super) fn label_value(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, _, text)| text.as_deref())
    }

    pub(super) fn text(&self, key: &str) -> Option<String> {
        self.label_value(key).map(str::to_owned)
    }
}

#[derive(Clone)]
pub(super) struct BandRefRow {
    pub(super) band_level: i64,
    pub(super) normal_band_id: String,
}

pub(super) use dtnext_rules_core::str_list as vec_strings;

pub(super) fn band_ref_rows(detail: &Record<'_>) -> Vec<(String, BandRefRow)> {
    detail.records("BandRef").filter_map(|entry| {
        let value = entry.table("Value")?;
        let band = BandRefRow {
            band_level: value.i64_or_zero("BandLevel"),
            normal_band_id: value.str("NormalBandId").unwrap_or_default().to_owned(),
        };
        Some((value.str("ItemId")?.to_owned(), band))
    }).collect()
}

pub(super) fn normal_band_id<'a>(detail: &Record<'a>, band: &'a str) -> &'a str {
    detail
        .records("BandRef")
        .filter_map(|row| row.table("Value"))
        .find(|row| row.str("ItemId") == Some(band))
        .and_then(|row| row.str("NormalBandId"))
        .filter(|id| !id.is_empty())
        .unwrap_or(band)
}

/// Commands that run when an actual source is acquired, compiled from this package's ordered Blackboard rows.
#[derive(Clone)]
pub(in crate::rlv2) enum Acquisition {
    Grant { id: String, count: i64 },
    Loss { id: String, count: i64 },
    Convert { from: String, to: String },
    Set { id: String, count: i64 },
    Mutation(usize),
    Virtue(usize),
    UpgradeDice,
    Pacify,
    FillScrap(String),
    BindChars { marker: String, count: usize },
    RevealNodes(String),
}

impl Acquisition {
    fn read(row: &RelicBuff) -> Option<Self> {
        let label = |name| row.label_value(name).filter(|v| !v.is_empty()).map(str::to_owned);
        let count = || row.num("count").filter(|v| v.is_finite() && v.fract() == 0.0 && *v >= 0.0 && *v < i64::MAX as f64).map(|v| v as i64);
        let positive = || count().filter(|n| *n > 0);
        // Location/draw conditions belong to their own entry, not ownership of a relic.
        let acquired = row.label_value("trig_type").is_none()
            && row.label_value("zone_type").is_none() && row.label_value("node").is_none();
        Some(match row.key.as_str() {
            "immediate_reward" if acquired => Self::Grant { id: label("id")?, count: positive()? },
            "immediate_cost" if acquired => Self::Loss { id: label("id")?, count: positive()? },
            "count_a_to_b" => Self::Convert { from: label("id_a")?, to: label("id_b")? },
            "item_cover_set" => Self::Set { id: label("id")?, count: count()? },
            "immediate_mutation" => Self::Mutation(usize::try_from(positive()?).ok()?),
            "immediate_virtue" => Self::Virtue(usize::try_from(positive()?).ok()?),
            "upgrade_dice" => Self::UpgradeDice,
            "wrath_pacify" => Self::Pacify,
            "scrap_fill_up" => Self::FillScrap(label("id")?),
            "rand_gain_char_buff" => Self::BindChars { marker:label("char_buff_list")?, count:usize::try_from(positive()?).ok()? },
            "immediate_zone_clear" => Self::RevealNodes(label("node")?),
            _ => return None,
        })
    }
}

#[derive(Default)]
pub(super) struct EffectDefinitionSet {
    effects: Vec<std::sync::Arc<RelicBuff>>,
    pub(in crate::rlv2) acquisition: Vec<(usize, Acquisition)>,
    pub(in crate::rlv2) initial_layer: Option<i64>,
    pub(in crate::rlv2) first_layer: Option<i64>,
    by_key: std::collections::BTreeMap<String, Vec<usize>>,
}

impl EffectDefinitionSet {
    fn read(row: &Record<'_>, id:&str) -> Option<Self> {
        let mut set = Self::default();
        for definition in row.list("Buffs")?.records() {
            let key = definition.str("Key")?.to_owned();
            let entries = definition.records("Blackboard").filter_map(|pair| Some((
                pair.str("Key")?.to_owned(), pair.f32("Value").map(f64::from),
                pair.str("ValueStr").map(str::to_owned),
            ))).collect();
            set.by_key.entry(key.clone()).or_default().push(set.effects.len());
            let buff = RelicBuff { key, entries };
            let ordinal = set.effects.len();
            if let Some(op) = Acquisition::read(&buff) { set.acquisition.push((ordinal, op)); }
            if buff.key.starts_with("layer_") {
                let init = buff.num("init").filter(|v| v.is_finite() && v.fract() == 0.0).map(|v| v as i64);
                if set.first_layer.is_none() { set.first_layer = init; }
                if set.initial_layer.is_none() && matches!(buff.key.as_str(), "layer_after_battle_data" | "layer_select_choice") {
                    if buff.label_value("src")==Some(id) { set.initial_layer=init.filter(|v| *v>0); }
                }
            }
            set.effects.push(std::sync::Arc::new(buff));
        }
        Some(set)
    }

    fn matching(&self, keys: &[&str]) -> impl Iterator<Item = (usize, &std::sync::Arc<RelicBuff>)> {
        let mut ordinals: Vec<_> = keys.iter().filter_map(|key| self.by_key.get(*key))
            .flatten().copied().collect();
        ordinals.sort_unstable();
        ordinals.dedup();
        ordinals.into_iter().map(|n| (n, &self.effects[n]))
    }
}

struct Slot {
    ordinal: usize,
    buffs: std::sync::OnceLock<Option<std::sync::Arc<EffectDefinitionSet>>>,
}
struct NativeTheme {
    bands: std::collections::HashSet<String>,
    relics: std::collections::HashMap<String, Slot>,
    squads: std::collections::HashMap<String, Slot>,
    operators: std::collections::HashMap<String, Slot>,
    /// Alias -> authored group row. Ambiguous membership is not a selectable family.
    upgrade_groups: std::collections::HashMap<String, Option<usize>>,
}
struct NativeIndex(std::collections::HashMap<String, NativeTheme>);

fn native_index(pkg: &Package) -> std::sync::Arc<NativeIndex> {
    pkg.cached_projection(|| {
        let mut themes = std::collections::HashMap::new();
        if let Some(root) = pkg.rogue_root() {
            for (theme, detail) in dtnext_data::record::key_values(root.list("Details")) {
                let bands = dtnext_data::record::key_values(detail.list("Items"))
                    .filter(|(_, item)| pkg.enum_name(RLV2_ITEM_TYPE_ENUM, item.i64_or_zero("Type")) == Some("BAND"))
                    .map(|(id, _)| id.to_owned()).collect();
                let sources = |table| -> std::collections::HashMap<String,Slot> { detail.records(table).enumerate().filter_map(|(ordinal, row)| {
                    Some((row.str("Key")?.to_owned(), Slot { ordinal, buffs: Default::default() }))
                }).collect() };
                let relics=sources("Relics");
                let squads=sources("SquadBuffData");
                let operators=sources("CharBuffData");
                let mut upgrade_groups = std::collections::HashMap::new();
                for (index, group) in detail.records("DifficultyUpgradeRelicGroups").enumerate() {
                    let Some(group) = group.table("Value") else { continue; };
                    let mut grades = std::collections::BTreeMap::new();
                    let mut valid = true;
                    for member in group.records("RelicData") {
                        let Some(id) = member.nonempty_str("RelicId") else { valid = false; break; };
                        let grade = member.i64_or_zero("EquivalentGrade");
                        if grade < 0 || !relics.contains_key(id) || grades.insert(grade, id).is_some() {
                            valid = false;
                            break;
                        }
                    }
                    if !valid || grades.len() < 2 || !grades.contains_key(&0) { continue; }
                    for id in grades.into_values() {
                        upgrade_groups.entry(id.to_owned())
                            .and_modify(|slot| *slot = None)
                            .or_insert(Some(index));
                    }
                }
                themes.insert(theme.to_owned(), NativeTheme { bands, relics, squads, operators, upgrade_groups });
            }
        }
        NativeIndex(themes)
    })
}

pub(super) fn find_relic<'a>(pkg: &'a Package, theme: &str, relic_id: &str) -> Option<Record<'a>> {
    let idx = native_index(pkg);
    let ordinal = idx.0.get(theme)?.relics.get(relic_id)?.ordinal;
    pkg.rogue_detail(theme)?.list("Relics")?.table(ordinal)?.table("Value")
}

pub(super) fn is_band(pkg: &Package, theme: &str, id: &str) -> bool {
    native_index(pkg).0.get(theme).is_some_and(|rows| rows.bands.contains(id))
}

fn relic_family_row<'a>(pkg: &'a Package, theme: &str, id: &str) -> Option<Record<'a>> {
    let index = native_index(pkg);
    let ordinal = index.0.get(theme)?.upgrade_groups.get(id)?.as_ref()?;
    pkg.rogue_detail(theme)?.list("DifficultyUpgradeRelicGroups")?.table(*ordinal)?.table("Value")
}

/// The grade-zero identity is stable across drops, purchases, and older saves.
pub(in crate::rlv2) fn base_relic_id<'a>(pkg: &'a Package, theme: &str, id: &'a str) -> &'a str {
    relic_family_row(pkg, theme, id)
        .and_then(|row| row.records("RelicData").find(|member| member.i64_or_zero("EquivalentGrade") == 0))
        .and_then(|row| row.nonempty_str("RelicId")).unwrap_or(id)
}

/// Select a single native variant at the run's equivalent grade, without mutating its saved slot.
pub(in crate::rlv2) fn effective_relic_id<'a>(pkg: &'a Package, current: &Value, id: &'a str) -> &'a str {
    resolve_relic_family(pkg,current,id).unwrap_or(id)
}

pub(super) fn resolve_relic_family<'a>(pkg: &'a Package, current: &Value, id: &str) -> Option<&'a str> {
    let game = &current["game"];
    let theme = game.field_str("theme")?;
    let grade = game.field_i64("equivalentGrade").or_else(|| game.field_i64("modeGrade")).unwrap_or(0);
    relic_family_row(pkg, theme, id)?
        .records("RelicData")
        .filter(|m| m.i64_or_zero("EquivalentGrade") <= grade)
        .max_by_key(|m| m.i64_or_zero("EquivalentGrade"))?
        .nonempty_str("RelicId")
}

pub(in crate::rlv2) fn has_relic_family(pkg: &Package, current: &Value, id: &str) -> bool {
    let theme = current["game"]["theme"].str_or_empty();
    let base = base_relic_id(pkg, theme, id);
    current["inventory"]["relic"].object_values()
        .filter_map(|row| row.field_str("id"))
        .any(|held| base_relic_id(pkg, theme, held) == base)
}

pub(in crate::rlv2) fn run_relic_buffs(pkg: &Package, current: &Value, theme: &str, id: &str) -> Option<Vec<RelicBuff>> {
    let id = if current["game"]["theme"].as_str() == Some(theme) { effective_relic_id(pkg,current,id) } else { id };
    relic_buffs(pkg, theme, id)
}

#[derive(PartialEq, Eq)]
struct SourceState {
    theme: String,
    run_theme: Option<String>,
    grade: Option<i64>,
    slots: Vec<(String,String,bool)>,
}

impl SourceState {
    fn read(theme: &str, current: &Value) -> Self {
        let game = &current["game"];
        Self {
            theme: theme.to_owned(), run_theme: game.field_str("theme").map(str::to_owned),
            grade: game.field_i64("equivalentGrade").or_else(||game.field_i64("modeGrade")),
            slots: current["inventory"]["relic"].object_entries().filter_map(|(slot,row)|
                Some((slot.clone(), row.field_str("id")?.to_owned(), row["used"] == true))).collect(),
        }
    }
}

struct SourceBinding {
    slot: String, used: bool, band: bool, definitions: std::sync::Arc<EffectDefinitionSet>,
}

#[derive(Default)]
pub(crate) struct RequestEffects {
    bindings: std::cell::RefCell<Option<(SourceState, Vec<SourceBinding>)>>,
}

impl RequestEffects {
    pub(super) fn project(&self, pkg: &Package, current: &Value, theme: &str, phase: &str,
        include_used: bool, bands_only: bool) -> super::buffs::BuffSet {
        let state = SourceState::read(theme,current);
        let mut cache = self.bindings.borrow_mut();
        if !cache.as_ref().is_some_and(|(old,_)| *old == state) {
            let bindings = state.slots.iter().filter_map(|(slot,id,used)| {
                let definitions = native_effects(pkg, theme, effective_relic_id(pkg,current,id))?;
                Some(SourceBinding { slot:slot.clone(), used:*used, band:is_band(pkg,theme,id), definitions })
            }).collect();
            *cache = Some((state,bindings));
        }
        let mut result = super::buffs::BuffSet::default();
        for source in &cache.as_ref().expect("current operation has a source binding").1 {
            if source.used && !include_used || bands_only && !source.band { continue; }
            result.bind_native(phase,&source.slot,&source.definitions.effects);
        }
        result
    }
}

/// Only the virtual sources actually carried by this run are bound; an operator marker is never a team effect.
pub(super) fn squad_triggers<'id>(pkg:&Package,theme:&str,ids:impl IntoIterator<Item=&'id str>,key:&str)
    -> Vec<(String,usize,std::sync::Arc<RelicBuff>)> {
    let mut result=Vec::new();
    let mut seen=std::collections::HashSet::new();
    for id in ids {
        if !seen.insert(id) { continue; }
        if let Some(source)=definitions(pkg,theme,id,SourceTable::Squad) {
            result.extend(source.matching(&[key]).map(|(ordinal,buff)|(id.to_owned(),ordinal,buff.clone())));
        }
    }
    result
}

pub(super) trait EffectInput {
    fn package(&self) -> &Package;
    fn effects(&self) -> Option<&RequestEffects> { None }
}

impl EffectInput for Package { fn package(&self) -> &Package { self } }
impl EffectInput for crate::Context<'_> {
    fn package(&self) -> &Package { self.package }
    fn effects(&self) -> Option<&RequestEffects> { Some(&self.reward_flow.effects) }
}

/// Package-only pure readers construct a phase view; action readers reuse the native bindings.
pub(super) fn dispatch_held(pkg: &Package, current: &Value, theme: &str, phase: &str,
    include_used: bool, bands_only: bool) -> super::buffs::BuffSet {
    RequestEffects::default().project(pkg,current,theme,phase,include_used,bands_only)
}

pub(super) fn inventory_buffs(pkg: &Package, current: &Value, theme: &str, include_used: bool)
    -> impl Iterator<Item=RelicBuff> {
    dispatch_held(pkg,current,theme,"held",include_used,false).into_buffs()
}

/// A phase freezes membership, not the source's mutable layer or use-state.
pub(super) struct EffectRef {
    pub slot: String,
    item: String,
    pub ordinal: usize,
    pub definition: std::sync::Arc<RelicBuff>,
}

impl EffectRef {
    pub(super) fn live(&self, current: &Value) -> bool {
        current["inventory"]["relic"].get(&self.slot)
            .is_some_and(|row| row["id"].as_str() == Some(self.item.as_str()) && row["used"] != true)
    }
}

pub(super) fn phase_sources(pkg: &Package, current: &Value, theme: &str, keys: &[&str]) -> Vec<EffectRef> {
    let mut bindings = Vec::new();
    for (slot, item) in current["inventory"]["relic"].object_entries() {
        let Some(id) = item.field_str("id").filter(|_| item["used"] != true) else { continue };
        let Some(group) = native_effects(pkg, theme, effective_relic_id(pkg, current, id)) else { continue };
        for (ordinal, definition) in group.matching(keys) {
            bindings.push(EffectRef { slot: slot.clone(), item: id.to_owned(), ordinal, definition: definition.clone() });
        }
    }
    bindings.sort_by(|a,b| a.slot.cmp(&b.slot).then_with(|| a.ordinal.cmp(&b.ordinal)));
    bindings
}

pub(super) fn slot_effects(pkg: &Package, current: &Value, theme: &str, keys: &[&str])
    -> Vec<(String, RelicBuff)> {
    phase_sources(pkg, current, theme, keys).into_iter()
        .map(|entry| (entry.slot, (*entry.definition).clone())).collect()
}

pub(super) fn active_relic_buffs<'a>(pkg: &'a Package, current: &'a Value, theme: &'a str)
    -> impl Iterator<Item = (&'a String, Vec<RelicBuff>)> {
    let mut slots: Vec<_> = current["inventory"]["relic"].object_entries().collect();
    slots.sort_by(|a,b| a.0.cmp(b.0));
    slots.into_iter().filter(|(_, row)| row["used"] != true).filter_map(move |(slot, row)| {
        let id = effective_relic_id(pkg, current, row.field_str("id")?);
        Some((slot, relic_buffs(pkg,theme,id)?))
    })
}

pub(in crate::rlv2) fn acquisition(pkg: &Package, current: &Value, theme: &str, id: &str) -> Option<std::sync::Arc<EffectDefinitionSet>> {
    let id = if current["game"]["theme"].as_str() == Some(theme) { effective_relic_id(pkg,current,id) } else { id };
    native_effects(pkg,theme,id)
}

#[derive(Clone, Copy)]
enum SourceTable { Relic, Squad, Operator }

fn definitions(pkg:&Package, theme:&str, id:&str, source:SourceTable) -> Option<std::sync::Arc<EffectDefinitionSet>> {
    let index=native_index(pkg);
    let theme_index=index.0.get(theme)?;
    let (table,slots)=match source {
        SourceTable::Relic => ("Relics",&theme_index.relics),
        SourceTable::Squad => ("SquadBuffData",&theme_index.squads),
        SourceTable::Operator => ("CharBuffData",&theme_index.operators),
    };
    let slot=slots.get(id)?;
    slot.buffs.get_or_init(||{
        let row=pkg.rogue_detail(theme)?.list(table)?.table(slot.ordinal)?.table("Value")?;
        Some(EffectDefinitionSet::read(&row,id)?.into())
    }).clone()
}

fn native_effects(pkg: &Package, theme: &str, id: &str) -> Option<std::sync::Arc<EffectDefinitionSet>> {
    definitions(pkg,theme,id,SourceTable::Relic)
}

/// Operator modifiers remain scoped to that operator; never add them to general held-relic queries.
pub(in crate::rlv2) fn operator_effect_exists(pkg:&Package,theme:&str,id:&str)->bool {
    definitions(pkg,theme,id,SourceTable::Operator).is_some()
}

pub(super) fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    Some(native_effects(pkg,theme,relic_id)?.effects.iter().map(|row| (**row).clone()).collect())
}

pub(super) fn dispatch_relic(pkg: &Package, theme: &str, relic_id:&str, phase:&str, owner:&str,
    effects:&mut super::buffs::BuffSet) -> Option<()> {
    effects.bind_native(phase, owner, &native_effects(pkg, theme, relic_id)?.effects);
    Some(())
}

const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

pub(super) fn roguelike_item_type(pkg: &Package, detail: &Record<'_>, item_id: &str) -> Option<String> {
    let kind = detail.dict_record("Items", item_id)?.i64_or_zero("Type");
    pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_owned)
}
