use dtnext_data::{List, Package, Record};

mod replication;
pub use replication::{
    duplicate_count, has_furniture_conversion, matching_replication_items,
    positive_replication_exchange, replicate_furniture, replication_entries, split_furniture,
};

pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GrantedItem {
    pub id: String,
    pub count: i64,
    #[serde(rename = "type")]
    pub ty: String,
}

impl GrantedItem {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "id": self.id, "count": self.count, "type": self.ty })
    }
}

pub fn item_type_name(package: &Package, value: i64) -> String {
    package
        .enum_name(ITEM_TYPE_ENUM, value)
        .unwrap_or("MATERIAL")
        .to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct RewardBundle {
    pub id: String,
    pub count: i64,
    #[serde(rename = "type")]
    pub item_type: String,
}

#[derive(Debug, Clone, Copy)]
pub enum RewardDecodeError {
    InvalidRecord,
    MissingId,
    InvalidCount,
    InvalidType,
}

impl RewardBundle {
    pub fn new(id: impl Into<String>, count: i64, item_type: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            count,
            item_type: item_type.into(),
        }
    }

    /// 解码官方 ItemBundle；缺字段保留原有缺省，不在转换时过滤奖励。
    pub fn from_record(package: &Package, bundle: Record<'_>) -> Self {
        Self {
            id: bundle.str("Id").unwrap_or("").to_string(),
            count: bundle.i64("Count").unwrap_or(0),
            item_type: item_type_name(package, bundle.i64("Type").unwrap_or(0)),
        }
    }

    pub fn try_from_record(
        package: &Package,
        record: Record<'_>,
        valid_id: impl FnOnce(&str) -> bool,
    ) -> Result<Self, RewardDecodeError> {
        let id = record
            .str("Id")
            .filter(|id| valid_id(id))
            .ok_or(RewardDecodeError::MissingId)?;
        let count = record
            .i64("Count")
            .filter(|&count| count > 0)
            .ok_or(RewardDecodeError::InvalidCount)?;
        let ty = record
            .i64("Type")
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
            .filter(|&ty| ty != "NONE")
            .ok_or(RewardDecodeError::InvalidType)?;
        Ok(Self::new(id, count, ty))
    }

    /// 首个无效条目即失败；列表是否允许为空由业务决定。
    pub fn try_from_list(
        package: &Package,
        list: List<'_>,
    ) -> Result<Vec<Self>, RewardDecodeError> {
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            let record = list.table(index).ok_or(RewardDecodeError::InvalidRecord)?;
            out.push(Self::try_from_record(package, record, |id| !id.is_empty())?);
        }
        Ok(out)
    }

    pub fn from_list(package: &Package, list: List<'_>) -> Vec<Self> {
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            if let Some(bundle) = list.table(index) {
                out.push(Self::from_record(package, bundle));
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct GrantOutcome {
    pub items: Vec<GrantedItem>,
    pub reward_items: Vec<serde_json::Value>,
}

/// 按类型和 ID 合并，保留首次出现的顺序。
pub fn merge_item(dst: &mut Vec<GrantedItem>, item: GrantedItem) {
    if let Some(existing) = dst.iter_mut().find(|d| d.id == item.id && d.ty == item.ty) {
        existing.count = existing.count.saturating_add(item.count);
    } else {
        dst.push(item);
    }
}

pub fn merge_items(dst: &mut Vec<GrantedItem>, src: Vec<GrantedItem>) {
    for item in src {
        merge_item(dst, item);
    }
}
