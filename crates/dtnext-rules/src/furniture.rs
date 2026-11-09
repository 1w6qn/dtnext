//! 家具（DIY 方案 / 加工站分解）用到的内容包索引。
//!
//! `building_data.CustomData.Furnitures`（官方 2918 条）是 `Dictionary<string, FurnitureData>`：
//! 每条含 `comfort`（舒适度）与 `processedProductId` / `processedProductCount`（加工站分解产物）。
//! 索引在分片启动时建一次；缺失的家具按"未知"处理（调用方走官方兜底值）。
//!
//! 对齐参考实现 DoctorateTs app/game/excel/building_excel.ts:getFurnitureInfo 与
//! app/game/modules/building/logic/manufacture.ts:workshopDecomposition。

use std::collections::HashMap;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

/// `building_data` 根记录的表名与类名。
pub const BUILDING_TABLE: &str = "building_data";
const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
/// 分解产物兜底（参考实现 `processedProductId ?? "30012"` / `processedProductCount ?? 2`）。
pub const DEFAULT_PRODUCT_ID: &str = "30012";
pub const DEFAULT_PRODUCT_COUNT: i64 = 2;

/// 单个家具的 Excel 信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FurnitureInfo {
    /// 舒适度（DIY 方案氛围求和用）。
    pub comfort: i64,
    /// 加工站分解产物 id（缺失时调用方回退 `30012`）。
    pub product_id: Option<String>,
    /// 单件分解产物数量（缺失时调用方回退 2）。
    pub product_count: Option<i64>,
    /// 家具主题 id（ThemeId，勋章 BuildingGotFurnitureThemeCount 按主题去重计数）。
    pub theme_id: Option<String>,
}

/// 家具 id → Excel 信息。
#[derive(Debug, Clone, Default)]
pub struct FurnitureIndex {
    map: HashMap<String, FurnitureInfo>,
}

impl FurnitureIndex {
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
        self.get(furniture_id).and_then(|info| info.theme_id.as_deref())
    }

    /// 分解产物 (itemId, count)：未知家具回退 `30012 × 2`（参考实现口径）。
    pub fn product(&self, furniture_id: &str) -> (String, i64) {
        match self.get(furniture_id) {
            Some(info) => (
                info.product_id.clone().unwrap_or_else(|| DEFAULT_PRODUCT_ID.to_string()),
                info.product_count.unwrap_or(DEFAULT_PRODUCT_COUNT).max(0),
            ),
            None => (DEFAULT_PRODUCT_ID.to_string(), DEFAULT_PRODUCT_COUNT),
        }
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
        let Some(key) = entry.str("Key") else { continue };
        let Some(value) = entry.table("Value") else { continue };
        index.map.insert(
            key.to_string(),
            FurnitureInfo {
                comfort: value.i64("Comfort").unwrap_or(0),
                product_id: value.str("ProcessedProductId").map(str::to_string),
                product_count: value.i64("ProcessedProductCount"),
                theme_id: value
                    .str("ThemeId")
                    .filter(|theme| !theme.is_empty())
                    .map(str::to_string),
            },
        );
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
    /// 拥有数量不足。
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
}

/// `/building/workshopDecomposition`：扣家具、按 Excel 产物入库存（先校验后扣，失败不落状态）。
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
    };
    if furni_id.is_empty() || times <= 0 {
        out.reject = Some(DecomposeReject::InvalidTimes);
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
    if owned < times {
        out.reject = Some(DecomposeReject::NotEnough);
        return Ok(out);
    }
    let remaining = owned - times;
    state.set_i64(&["building", "furniture", furni_id, "count"], remaining)?;
    let (product_id, per) = index.product(furni_id);
    let total = per.saturating_mul(times);
    if total > 0 {
        state.inventory_add(&product_id, total)?;
    }
    out.applied = true;
    out.remaining = remaining;
    out.product_id = product_id;
    out.product_count = total;
    Ok(out)
}
