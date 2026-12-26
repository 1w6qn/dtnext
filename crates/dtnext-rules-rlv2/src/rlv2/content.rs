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
        self.root(RLV2_TABLE)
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

pub(super) fn customize_data<'a>(root: &Record<'a>, theme: &str) -> Option<Record<'a>> {
    let field = match theme {
        "rogue_1" => "Rl01",
        "rogue_2" => "Rl02",
        "rogue_3" => "Rl03",
        "rogue_4" => "Rl04",
        "rogue_5" => "Rl05",
        "rogue_6" => "Rl06",
        _ => return None,
    };
    root.table("CustomizeData")?.table(field)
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
    fn from_record(buff: Record<'_>) -> Option<Self> {
        let key = buff.nonempty_str("Key")?.to_owned();
        let board = buff.table_list_or_empty("Blackboard")?;
        let mut entries = Vec::with_capacity(board.len());
        for index in 0..board.len() {
            let pair = board.table(index)?;
            let name = pair.nonempty_str("Key")?;
            let text = pair.str("ValueStr");
            // 仅文本参数没有数值，纯数值参数省略的 Value 仍是 0。
            let number = if text.is_some() && !pair.has("Value") {
                None
            } else {
                Some(f64::from(pair.f32("Value")?))
            };
            entries.push((name.to_owned(), number, text.map(str::to_owned)));
        }
        Some(Self { key, entries })
    }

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

pub(super) fn band_ref_rows(detail: &Record<'_>) -> RuleResult<Vec<(String, BandRefRow)>> {
    let refs = detail.list("BandRef").or_internal("分队关联表缺失")?;
    (0..refs.len()).map(|i| {
        let entry = refs.table(i).or_internal("分队关联记录无效")?;
        let id = entry.nonempty_str("Key").or_internal("分队编号缺失")?;
        let value = entry.table("Value").or_internal("分队关联配置缺失")?;
        let band = BandRefRow {
            band_level: value.require_i64("BandLevel")?,
            normal_band_id: value.nonempty_str("NormalBandId").or_internal("基础分队编号缺失")?.to_owned(),
        };
        Ok((id.to_owned(), band))
    }).collect()
}

pub(super) fn normal_band_id<'a>(detail: &Record<'a>, band: &'a str) -> &'a str {
    detail.dict_record("BandRef", band)
        .and_then(|row| row.nonempty_str("NormalBandId"))
        .unwrap_or(band)
}

struct Slot {
    ordinal: usize,
    buffs: std::sync::OnceLock<Option<Vec<RelicBuff>>>,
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
                    .filter(|(_, item)| item_type_name(item) == Some("BAND"))
                    .map(|(id, _)| id.to_owned()).collect();
                let relics: std::collections::HashMap<_, _> = detail.record_positions("Relics").filter_map(|(ordinal, row)| {
                    Some((row.str("Key")?.to_owned(), Slot { ordinal, buffs: Default::default() }))
                }).collect();
                let mut upgrade_groups = std::collections::HashMap::new();
                for (index, group) in detail.record_positions("DifficultyUpgradeRelicGroups") {
                    let Some(group) = group.table("Value") else { continue; };
                    let mut grades = std::collections::BTreeMap::new();
                    let mut valid = true;
                    for member in group.records("RelicData") {
                        let Some(id) = member.nonempty_str("RelicId") else { valid = false; break; };
                        let Some(grade) = member.i64("EquivalentGrade") else { valid = false; break; };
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
        .and_then(|row| row.list("RelicData")?.find_by_i64("EquivalentGrade", 0))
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
        .filter_map(|member| Some((member.i64("EquivalentGrade")?, member)))
        .filter(|(minimum, _)| *minimum <= grade)
        .max_by_key(|(minimum, _)| *minimum)?
        .1.nonempty_str("RelicId")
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

/// Project native slots in save order. A used slot cannot re-enter a live
/// phase unless that caller explicitly includes it (old saves use this for
/// persistent passives). Virtual origins never enter the inventory.
pub(super) fn dispatch_held(pkg: &Package, current: &Value, theme: &str, phase: &str,
    include_used: bool, bands_only: bool) -> super::buffs::BuffSet {
    let mut result = super::buffs::BuffSet::default();
    for (slot,item) in current["inventory"]["relic"].object_entries() {
        let Some(id) = item["id"].as_str() else { continue };
        if !include_used && item["used"] == true || bands_only && !is_band(pkg,theme,id) { continue; }
        let effective = effective_relic_id(pkg, current, id);
        dispatch_relic(pkg, theme, effective, phase, slot, &mut result);
    }
    result
}

pub(super) fn inventory_buffs(pkg: &Package, current: &Value, theme: &str, include_used: bool)
    -> impl Iterator<Item=RelicBuff> {
    dispatch_held(pkg,current,theme,"held",include_used,false).into_buffs()
}

pub(super) fn slot_effects(
    pkg: &Package, current: &Value, theme: &str, keys: &[&str],
) -> Vec<(String, RelicBuff)> {
    active_relic_buffs(pkg, current, theme).flat_map(|(slot, buffs)| {
        buffs.into_iter()
            .filter(|buff| keys.contains(&buff.key.as_str()))
            .map(move |buff| (slot.clone(), buff))
    }).collect()
}

pub(super) fn active_relic_buffs<'a>(
    pkg: &'a Package, current: &'a Value, theme: &'a str,
) -> impl Iterator<Item = (&'a String, Vec<RelicBuff>)> {
    let mut relics: Vec<_> = current["inventory"]["relic"].object_entries().collect();
    relics.sort_by(|left, right| left.0.cmp(right.0));
    relics.into_iter()
        .filter(|(_, relic)| relic["used"].as_bool() != Some(true))
        .filter_map(move |(slot, relic)| {
            let mut set = super::buffs::BuffSet::default();
            let id = effective_relic_id(pkg, current, relic["id"].as_str()?);
            dispatch_relic(pkg, theme, id, "held", slot, &mut set)?;
            Some((slot,set.into_buffs().collect()))
        })
}

pub(super) fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    let mut set = super::buffs::BuffSet::default();
    dispatch_relic(pkg,theme,relic_id,"collection",relic_id,&mut set)?;
    Some(set.into_buffs().collect())
}

pub(super) fn dispatch_relic(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    phase: &str,
    owner: &str,
    effects: &mut super::buffs::BuffSet,
) -> Option<()> {
    let idx = native_index(pkg);
    let slot = idx.0.get(theme)?.relics.get(relic_id)?;
    let native = slot.buffs.get_or_init(|| {
        let row = pkg.rogue_detail(theme)?.list("Relics")?.table(slot.ordinal)?.table("Value")?;
        if row.str("Id")? != relic_id {
            return None;
        }
        let buffs = row.list("Buffs")?;
        (0..buffs.len())
            .map(|index| RelicBuff::from_record(buffs.table(index)?))
            .collect()
    }).as_ref()?;
    effects.extend_source(phase, owner, native.iter().cloned());
    Some(())
}

pub(super) fn item_type_name<'a>(item: &Record<'a>) -> Option<&'a str> {
    item.enum_name("Type", "enum__Torappu_RoguelikeGameItemType")
}

pub(super) fn roguelike_item_type<'a>(detail: &Record<'a>, item_id: &str) -> Option<&'a str> {
    item_type_name(&detail.dict_record("Items", item_id)?)
}
