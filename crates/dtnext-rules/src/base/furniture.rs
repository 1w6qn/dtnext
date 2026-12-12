//! 家具（DIY 方案 / 加工站分解）用到的内容包索引。
//!
//! `building_data.CustomData.Furnitures`（官方 2918 条）是 `Dictionary<string, FurnitureData>`：
//! 每条含 `comfort`（舒适度）、`processedProductId` / `processedProductCount`（加工站分解主产物）
//! 与 `processedByProductPercentage` / `processedByProductGroup`（分解副产物：整数百分比 + 加权池）。
//! 索引在分片启动时建一次；正常分解拒绝未知家具，已摆放的 inUse 数量不可分解。
//!
//! 副产物随机性：WAL 只记 `{furniId, times}`，随机源由 `(dnExt.building.decomposeSeq 计数器,
//! furniId, times)` 哈希成固定种子（复用 [`crate::workshop_synth::SeededRng`]）。计数器随
//! redb 快照 / WAL 重放持久，同一前置状态 + 同一记录顺序 ⇒ 实时与重放结果逐字一致。
//!
//! 对齐参考实现 DoctorateTs app/game/excel/building_excel.ts:getFurnitureInfo 与
//! app/game/modules/building/logic/manufacture.ts:workshopDecomposition。

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::workshop_synth::{SeededRng, WorkshopRng};

/// `building_data` 根记录的表名与类名。
pub const BUILDING_TABLE: &str = "building_data";
const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
/// 分解产物兜底（参考实现 `processedProductId ?? "30012"` / `processedProductCount ?? 2`）。
pub const DEFAULT_PRODUCT_ID: &str = "30012";
pub const DEFAULT_PRODUCT_COUNT: i64 = 2;
/// 单件分解副产物概率上限（`ProcessedByProductPercentage` 是整数百分比）。
const MAX_BYPRODUCT_PERCENTAGE: i64 = 100;
/// 分解随机序列的 dnExt 计数路径（随快照 / WAL 重放持久，永不客户端可见）。
const DECOMPOSE_SEQ_PATH: &[&str] = &["building", "decomposeSeq"];

/// 分解副产物池的一项（`FurnitureData.ProcessedByProductGroup` 的 `WorkshopExtraWeightItem`）。
///
/// 与加工站合成的 `ExtraOutcomeGroup` 同型：命中后按 `Weight` 加权只出一件，`ItemCount` 缺省 1。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByProductItem {
    pub item_id: String,
    pub item_count: i64,
    /// 权重；内容包省略默认值时为 1。
    pub weight: i64,
}

/// 单个家具的 Excel 信息。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FurnitureInfo {
    /// 舒适度（DIY 方案氛围求和用）。
    pub comfort: i64,
    /// 加工站分解产物 id（缺失时调用方回退 `30012`）。
    pub product_id: Option<String>,
    /// 单件分解产物数量（缺失时调用方回退 2）。
    pub product_count: Option<i64>,
    /// 家具主题 id（ThemeId，勋章 BuildingGotFurnitureThemeCount 按主题去重计数）。
    pub theme_id: Option<String>,
    /// 单件分解产出副产物的概率（整数百分比 0-100，`ProcessedByProductPercentage`）。
    pub byproduct_percentage: i64,
    /// 副产物加权池（`ProcessedByProductGroup`；空 = 无副产物配置）。
    pub byproduct_group: Vec<ByProductItem>,
}

/// 家具 id → Excel 信息。
///
/// 除逐件信息外，还维护「主题 → 内容包里该主题的家具件数」，供勋章
/// `BuildingGotFurnitureThemeCount` 统计「完整收集的主题数」用（官服口径，见
/// `medal_progress::furniture_theme_count`）。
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

    /// 单件舒适度（未知家具 0）。
    pub fn comfort(&self, furniture_id: &str) -> i64 {
        self.get(furniture_id).map(|info| info.comfort).unwrap_or(0)
    }

    /// 家具主题 id（无主题的家具返回 None）。
    pub fn theme(&self, furniture_id: &str) -> Option<&str> {
        self.get(furniture_id)
            .and_then(|info| info.theme_id.as_deref())
    }

    /// 某主题在内容包里的家具件数（未知主题返回 0）。
    pub fn theme_total(&self, theme_id: &str) -> i64 {
        self.theme_totals.get(theme_id).copied().unwrap_or(0)
    }

    /// 「完整收集」的主题数：拥有的该主题家具件数 ≥ 内容包里该主题的件数。
    ///
    /// 官服口径（medal_build_furniset_01/02/03）：真实存档拥有 142 件家具、覆盖 13 个主题，
    /// 但集齐的只有 4 个（furniM_set_basicRoom 15/15、furni_set_photoStudio 19/19、
    /// furni_set_snowVenue 18/18、furni_set_warehouse 12/12），官服勋章 val 恰为
    /// [[4,5]]/[[4,10]]；按「去重主题数」（13）回算会误点亮（2026-11-12 官服存档对拍）。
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

    /// 分解产物 (itemId, count)：未知家具回退 `30012 × 2`（参考实现口径）。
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

    /// 分解副产物配置 `(整数百分比, 加权池)`；无配置/未知家具返回 `(0, 空)`。
    pub fn byproduct(&self, furniture_id: &str) -> (i64, &[ByProductItem]) {
        match self.get(furniture_id) {
            Some(info) => (info.byproduct_percentage, &info.byproduct_group),
            None => (0, &[]),
        }
    }

    /// 插入一条索引（测试/探针构造合成索引用；生产路径只走 [`load_furniture_index`]）。
    ///
    /// 同 id 覆盖时同步扣减旧主题计数，保证 `theme_total` 与索引内容一致。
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

/// 从内容包读家具表（缺表/缺字段返回空索引）。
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
    /// DIY 方案（墙纸/地板/地毯/其它家具）的舒适度求和（未知家具按 0）。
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

/// 分解被拒绝的原因（参考实现是静默 `return`，这里保留原因用于日志）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecomposeReject {
    /// `furniId` 为空或 `times <= 0`。
    InvalidTimes,
    /// 存档里没有这件家具。
    FurnitureMissing,
    /// 内容包中没有这件家具，不能按默认产物分解。
    UnknownFurniture,
    /// 可用数量不足（正常请求为 count-inUse，历史 WAL 为 count）。
    NotEnough,
}

/// `/building/workshopDecomposition` 的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct DecompositionOutcome {
    pub applied: bool,
    pub reject: Option<DecomposeReject>,
    pub furni_id: String,
    pub times: i64,
    /// 分解后剩余数量。
    pub remaining: i64,
    pub product_id: String,
    /// 实际入账的产物数量（单件产物 × 次数）。
    pub product_count: i64,
    /// 本次分解入账的副产物 `(itemId, 数量)`（同 id 已合并；无副产物时为空）。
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
        crate::item::Resource::Inventory(&product_id).credit(state, total)?;
    }
    out.applied = true;
    out.remaining = remaining;
    out.product_id = product_id;
    out.product_count = total;

    // 副产物（B 第一百四十二切片）：内容包 `ProcessedByProductPercentage`（整数百分比）×
    // `ProcessedByProductGroup`（加权池，命中只出一件）。官方 2.7.71 数据全为 0/空，
    // 因此真实档始终走「无副产物」分支、不写 dnExt 计数器；换包/构造索引才产生随机。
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
            crate::item::Resource::Inventory(&item_id).credit(state, item_count)?;
            merge_bundle(&mut gained, item_id, item_count);
        }
        // 只有真正掷过随机才推进计数器，保证官方数据下 dnExt 保持缺席。
        crate::ext::ext_set_i64(state, DECOMPOSE_SEQ_PATH, counter.saturating_add(1))?;
        out.byproduct = gained;
    }
    Ok(out)
}

/// 分解副产物随机种子：`(dnExt 计数器, furniId, times)` 的 FNV-1a 64。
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

/// 按 `Weight` 加权从副产物池抽一件（池非空由调用方保证；空池返回 None）。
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

/// 把 `(itemId, 数量)` 合并进结果列表（同 id 累加，保留首次出现顺序）。
fn merge_bundle(list: &mut Vec<(String, i64)>, item_id: String, item_count: i64) {
    if let Some(entry) = list.iter_mut().find(|(id, _)| *id == item_id) {
        entry.1 += item_count;
    } else {
        list.push((item_id, item_count));
    }
}
