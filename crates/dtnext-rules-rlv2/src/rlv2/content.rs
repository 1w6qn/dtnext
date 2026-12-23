use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::RLV2_TABLE;

pub(super) trait RogueTables {
    fn rogue_root(&self) -> Option<Record<'_>>;
    fn rogue_topic(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_detail(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_module(&self, theme: &str) -> Option<Record<'_>>;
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

    fn rogue_module(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Modules", theme)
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

#[derive(Default)]
pub(super) struct EffectDefinitionSet {
    effects: Vec<std::sync::Arc<RelicBuff>>,
    by_key: std::collections::BTreeMap<String, Vec<usize>>,
}

impl EffectDefinitionSet {
    fn read(row: &Record<'_>) -> Option<Self> {
        let mut set = Self::default();
        for definition in row.list("Buffs")?.records() {
            let key = definition.str("Key")?.to_owned();
            let entries = definition.records("Blackboard").filter_map(|pair| Some((
                pair.str("Key")?.to_owned(), pair.f32("Value").map(f64::from),
                pair.str("ValueStr").map(str::to_owned),
            ))).collect();
            set.by_key.entry(key.clone()).or_default().push(set.effects.len());
            set.effects.push(std::sync::Arc::new(RelicBuff { key, entries }));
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
                let relics: std::collections::HashMap<_, _> = detail.records("Relics").enumerate().filter_map(|(ordinal, row)| {
                    Some((row.str("Key")?.to_owned(), Slot { ordinal, buffs: Default::default() }))
                }).collect();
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
                themes.insert(theme.to_owned(), NativeTheme { bands, relics, upgrade_groups });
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

fn native_effects(pkg: &Package, theme: &str, id: &str) -> Option<std::sync::Arc<EffectDefinitionSet>> {
    let index = native_index(pkg);
    let slot = index.0.get(theme)?.relics.get(id)?;
    slot.buffs.get_or_init(|| {
        let row = pkg.rogue_detail(theme)?.list("Relics")?.table(slot.ordinal)?.table("Value")?;
        Some(EffectDefinitionSet::read(&row)?.into())
    }).clone()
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
