use std::collections::{BTreeMap, HashMap};

use dtnext_rules_core::tables::BUILDING_ROOT_CLASS;
use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use dtnext_rules_core::random::{SeededRng, RandomSource};

pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub const DEFAULT_PRODUCT_ID: &str = "30012";
pub const DEFAULT_PRODUCT_COUNT: i64 = 2;
const MAX_BYPRODUCT_PERCENTAGE: i64 = 100;
const DECOMPOSE_SEQ_PATH: &[&str] = &["building", "decomposeSeq"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByProductItem {
    pub item_id: String,
    pub item_count: i64,
    pub weight: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FurnitureInfo {
    pub comfort: i64,
    pub product_id: Option<String>,
    pub product_count: Option<i64>,
    pub theme_id: Option<String>,
    /// 单件分解产出副产物的概率（整数百分比 0-100，`ProcessedByProductPercentage`）。
    pub byproduct_percentage: i64,
    pub byproduct_group: Vec<ByProductItem>,
}

#[derive(Debug, Clone, Default)]
pub struct FurnitureIndex {
    map: HashMap<String, FurnitureInfo>,
    theme_totals: HashMap<String, i64>,
    comfort_groups: Vec<ComfortGroup>,
    group_memberships: HashMap<String, Vec<GroupMembership>>,
}

#[derive(Debug, Clone)]
struct ComfortGroup {
    threshold: i64,
    bonus: i64,
}

#[derive(Debug, Clone)]
struct GroupMembership {
    group: usize,
    required_copies: i64,
}

impl FurnitureIndex {
    /// 同一房间实际摆放的套件得分，与持有主题进度和单件重复计分上限无关。
    pub(crate) fn room_group_comfort(&self, placed: &BTreeMap<String, i64>) -> i64 {
        let mut matched = HashMap::<usize, i64>::new();
        for (id, copies) in placed {
            for membership in self.group_memberships.get(id).into_iter().flatten() {
                let count = matched.entry(membership.group).or_default();
                *count = count.saturating_add((*copies).min(membership.required_copies));
            }
        }
        matched.into_iter().fold(0i64, |sum, (group, count)| {
            let group = &self.comfort_groups[group];
            if count >= group.threshold {
                sum.saturating_add(group.bonus)
            } else {
                sum
            }
        })
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn get(&self, furniture_id: &str) -> Option<&FurnitureInfo> {
        self.map.get(furniture_id)
    }

    pub fn contains(&self, furniture_id: &str) -> bool {
        self.map.contains_key(furniture_id)
    }

    pub fn comfort(&self, furniture_id: &str) -> i64 {
        self.get(furniture_id).map(|info| info.comfort).unwrap_or(0)
    }

    pub fn theme(&self, furniture_id: &str) -> Option<&str> {
        self.get(furniture_id)
            .and_then(|info| info.theme_id.as_deref())
    }

    pub fn theme_total(&self, theme_id: &str) -> i64 {
        self.theme_totals.get(theme_id).copied().unwrap_or(0)
    }

    // 官服勋章按集齐的主题计数。实测存档覆盖 13 个主题，集齐 4 个，进度为 4。
    pub fn complete_theme_count<'a>(&self, owned_ids: impl Iterator<Item = &'a str>) -> i64 {
        let mut owned: HashMap<&str, i64> = HashMap::new();
        for furniture_id in owned_ids {
            if let Some(theme) = self.theme(furniture_id) {
                *owned.entry(theme).or_insert(0) += 1;
            }
        }
        owned
            .into_iter()
            .filter(|(theme, count)| *count >= self.theme_total(theme))
            .count() as i64
    }

    pub fn product(&self, furniture_id: &str) -> (String, i64) {
        match self.get(furniture_id) {
            Some(info) => (
                info.product_id
                    .clone()
                    .unwrap_or_else(|| DEFAULT_PRODUCT_ID.to_string()),
                info.product_count.unwrap_or(DEFAULT_PRODUCT_COUNT).max(0),
            ),
            None => (DEFAULT_PRODUCT_ID.to_string(), DEFAULT_PRODUCT_COUNT),
        }
    }

    pub fn byproduct(&self, furniture_id: &str) -> (i64, &[ByProductItem]) {
        match self.get(furniture_id) {
            Some(info) => (info.byproduct_percentage, &info.byproduct_group),
            None => (0, &[]),
        }
    }

    pub fn insert(&mut self, furniture_id: impl Into<String>, info: FurnitureInfo) {
        let furniture_id = furniture_id.into();
        if let Some(previous) = self.map.get(&furniture_id) {
            if let Some(theme) = previous.theme_id.as_deref() {
                if let Some(count) = self.theme_totals.get_mut(theme) {
                    *count = (*count - 1).max(0);
                }
            }
        }
        if let Some(theme) = info.theme_id.as_deref() {
            *self.theme_totals.entry(theme.to_string()).or_insert(0) += 1;
        }
        self.map.insert(furniture_id, info);
    }
}

pub fn load_furniture_index(package: &Package) -> FurnitureIndex {
    let mut index = FurnitureIndex::default();
    let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
        return index;
    };
    let Some(custom) = root.table("CustomData") else {
        return index;
    };
    let Some(list) = custom.list("Furnitures") else {
        return index;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let byproduct_percentage = value
            .i64("ProcessedByProductPercentage")
            .unwrap_or(0)
            .clamp(0, MAX_BYPRODUCT_PERCENTAGE);
        let mut byproduct_group = Vec::new();
        if let Some(group) = value.list("ProcessedByProductGroup") {
            for j in 0..group.len() {
                let Some(item) = group.table(j) else { continue };
                let Some(item_id) = item.str("ItemId") else {
                    continue;
                };
                byproduct_group.push(ByProductItem {
                    item_id: item_id.to_string(),
                    item_count: item.i64("ItemCount").unwrap_or(1).max(1),
                    weight: item.i64("Weight").unwrap_or(1).max(1),
                });
            }
        }
        index.insert(
            key.to_string(),
            FurnitureInfo {
                comfort: value.i64("Comfort").unwrap_or(0),
                product_id: value.str("ProcessedProductId").map(str::to_string),
                product_count: value.i64("ProcessedProductCount"),
                theme_id: value
                    .str("ThemeId")
                    .filter(|theme| !theme.is_empty())
                    .map(str::to_string),
                byproduct_percentage,
                byproduct_group,
            },
        );
    }
    if let Some(groups) = custom.list("Groups") {
        for entry in (0..groups.len()).filter_map(|i| groups.table(i)) {
            let Some(row) = entry.table("Value") else {
                continue;
            };
            let (Some(threshold), Some(bonus), Some(members)) = (
                row.i64("Count").filter(|count| *count > 0),
                row.i64("Comfort").filter(|comfort| *comfort > 0),
                row.list("Furniture"),
            ) else {
                continue;
            };
            if threshold as u64 > members.len() as u64 {
                continue;
            }
            let mut requirements = BTreeMap::<&str, i64>::new();
            for id in (0..members.len()).map(|i| members.str(i)) {
                let Some(id) = id.filter(|id| index.contains(id)) else {
                    requirements.clear();
                    break;
                };
                *requirements.entry(id).or_default() += 1;
            }
            if requirements.is_empty() {
                continue;
            }
            let group = index.comfort_groups.len();
            index.comfort_groups.push(ComfortGroup { threshold, bonus });
            for (id, required_copies) in requirements {
                index
                    .group_memberships
                    .entry(id.to_owned())
                    .or_default()
                    .push(GroupMembership { group, required_copies });
            }
        }
    }
    index
}

impl FurnitureIndex {
    pub fn solution_comfort(&self, solution: &serde_json::Value) -> i64 {
        let mut total = 0i64;
        let Some(object) = solution.as_object() else {
            return 0;
        };
        for key in ["wallPaper", "floor"] {
            if let Some(id) = object.get(key).and_then(serde_json::Value::as_str) {
                total += self.comfort(id);
            }
        }
        for key in ["carpet", "other"] {
            let Some(list) = object.get(key).and_then(serde_json::Value::as_array) else {
                continue;
            };
            for item in list {
                let Some(id) = item.get("id").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                total += self.comfort(id);
            }
        }
        total
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecomposeReject {
    InvalidTimes,
    FurnitureMissing,
    UnknownFurniture,
    NotEnough,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecompositionOutcome {
    pub applied: bool,
    pub reject: Option<DecomposeReject>,
    pub furni_id: String,
    pub times: i64,
    pub remaining: i64,
    pub product_id: String,
    pub product_count: i64,
    pub byproduct: Vec<(String, i64)>,
}
pub fn decompose_furniture(
    state: &mut PlayerState,
    index: &FurnitureIndex,
    furni_id: &str,
    times: i64,
) -> Result<DecompositionOutcome> {
    let mut out = DecompositionOutcome {
        applied: false,
        reject: None,
        furni_id: furni_id.to_string(),
        times,
        remaining: 0,
        product_id: String::new(),
        product_count: 0,
        byproduct: Vec::new(),
    };
    if furni_id.is_empty() || times <= 0 {
        out.reject = Some(DecomposeReject::InvalidTimes);
        return Ok(out);
    }
    if !index.contains(furni_id) {
        out.reject = Some(DecomposeReject::UnknownFurniture);
        return Ok(out);
    }
    let Some(entry) = state.get(&["building", "furniture", furni_id]) else {
        out.reject = Some(DecomposeReject::FurnitureMissing);
        return Ok(out);
    };
    let owned = entry
        .get("count")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let in_use = entry
        .get("inUse")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let available = owned.saturating_sub(in_use);
    if available < times {
        out.reject = Some(DecomposeReject::NotEnough);
        return Ok(out);
    }
    let remaining = owned - times;
    state.set_i64(&["building", "furniture", furni_id, "count"], remaining)?;
    let (product_id, per) = index.product(furni_id);
    let total = per.saturating_mul(times);
    if total > 0 {
        dtnext_rules_core::item::Resource::Inventory(&product_id).credit(state, total)?;
    }
    out.applied = true;
    out.remaining = remaining;
    out.product_id = product_id;
    out.product_count = total;

    // ProcessedByProductPercentage 是每件独立命中的整数百分比，命中后按权重选一项。
    let (percentage, group) = index.byproduct(furni_id);
    if percentage > 0 && !group.is_empty() {
        let counter = crate::ext::ext_get_i64(state, DECOMPOSE_SEQ_PATH).unwrap_or(0);
        // 相同家具和数量的连续分解也要使用不同的随机序列。
        let mut rng = SeededRng::new(decompose_seed(counter, furni_id, times));
        let chance = percentage as f64 / 100.0;
        let mut gained: Vec<(String, i64)> = Vec::new();
        for _ in 0..times {
            if rng.next_f64() >= chance {
                continue;
            }
            let Some((item_id, item_count)) = weighted_byproduct(&mut rng, group) else {
                continue;
            };
            if item_count <= 0 {
                continue;
            }
            dtnext_rules_core::item::Resource::Inventory(&item_id).credit(state, item_count)?;
            merge_bundle(&mut gained, item_id, item_count);
        }
        crate::ext::ext_set_i64(state, DECOMPOSE_SEQ_PATH, counter.saturating_add(1))?;
        out.byproduct = gained;
    }
    Ok(out)
}

fn decompose_seed(counter: i64, furni_id: &str, times: i64) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for byte in (counter as u64).to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    for byte in furni_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    for byte in times.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn weighted_byproduct(rng: &mut SeededRng, group: &[ByProductItem]) -> Option<(String, i64)> {
    if group.is_empty() {
        return None;
    }
    let total_weight: i64 = group.iter().map(|item| item.weight.max(1)).sum();
    let mut pick = rng.next_f64() * total_weight as f64;
    for item in group {
        pick -= item.weight.max(1) as f64;
        if pick <= 0.0 {
            return Some((item.item_id.clone(), item.item_count.max(1)));
        }
    }
    let last = group.last()?;
    Some((last.item_id.clone(), last.item_count.max(1)))
}

fn merge_bundle(list: &mut Vec<(String, i64)>, item_id: String, item_count: i64) {
    if let Some(entry) = list.iter_mut().find(|(id, _)| *id == item_id) {
        entry.1 += item_count;
    } else {
        list.push((item_id, item_count));
    }
}
