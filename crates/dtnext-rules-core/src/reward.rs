use crate::prelude::*;
use dtnext_data::List;

mod replication {
    use super::{RewardBundle, ITEM_TYPE_ENUM};
    use crate::prelude::*;
    use dtnext_data::List;

    pub fn has_furniture_conversion(package: &Package, activity_id: &str, item_id: &str) -> bool {
        furniture_conversion(package, activity_id, item_id).is_some()
    }

    pub fn replication_entries<'a>(package: &'a Package, edition: &str) -> Option<List<'a>> {
        package
            .record("replicate_table", "Replications", edition)?
            .list("ReplicateList")
    }

    pub fn matching_replication_items<'a: 'id, 'id>(
        entries: List<'a>,
        item_id: &'id str,
    ) -> impl Iterator<Item = (Record<'a>, Record<'a>)> + 'id {
        entries.records().filter_map(move |row| {
            let item = row.table("Item")?;
            (item.str("Id") == Some(item_id)).then_some((row, item))
        })
    }

    /// 孤星和玛莉娅·临光只校验凭证 ID 和数量，跳过不完整的行。
    pub fn positive_replication_exchange(
        package: &Package,
        edition: &str,
        item_id: &str,
    ) -> Option<(i64, i64)> {
        matching_replication_items(replication_entries(package, edition)?, item_id).find_map(
            |(row, item)| {
                let currency = row.table("ReplicateTokenItem")?;
                if currency.str("Id") != Some("REP_COIN") {
                    return None;
                }
                let limit = item.i64("Count").filter(|count| *count > 0)?;
                let value = currency.i64("Count").filter(|count| *count > 0)?;
                Some((limit, value))
            },
        )
    }

    fn furniture_conversion<'a>(
        package: &'a Package,
        activity_id: &str,
        item_id: &str,
    ) -> Option<(dtnext_data::Record<'a>, dtnext_data::Record<'a>)> {
        matching_replication_items(replication_entries(package, activity_id)?, item_id).next()
    }

    pub fn duplicate_count(count: i64, owned: i64, limit: i64) -> i64 {
        let available = limit.saturating_sub(owned).max(0);
        count.saturating_sub(available).max(0)
    }

    pub fn split_furniture(
        state: &mut PlayerState,
        reward: &RewardBundle,
        limit: i64,
        vouchers: impl FnOnce(i64) -> RuleResult<i64>,
    ) -> RuleResult<Vec<RewardBundle>> {
        let owned = state
            .get_i64_or_zero(&["building", "furniture", &reward.id, "count"])
            .max(0);
        let duplicates = duplicate_count(reward.count, owned, limit);
        let furniture = reward.count - duplicates;
        let mut rewards = Vec::with_capacity(2);
        if furniture > 0 {
            rewards.push(RewardBundle::new(&reward.id, furniture, "FURN"));
        }
        // 未超限时不读取凭证配置，部分条目只有家具定义。
        if duplicates > 0 {
            rewards.push(RewardBundle::new(
                "REP_COIN",
                vouchers(duplicates)?,
                "REP_COIN",
            ));
        }
        Ok(rewards)
    }

    pub fn replicate_furniture(
        state: &mut PlayerState,
        package: &Package,
        activity_id: &str,
        reward: &RewardBundle,
    ) -> RuleResult<Vec<RewardBundle>> {
        let (entry, item) = furniture_conversion(package, activity_id, &reward.id)
            .or_internal("缺少复刻家具转换定义")?;
        let valid = 1..=i64::from(i32::MAX);
        let limit = item
            .i64("Count")
            .filter(|count| valid.contains(count))
            .or_internal("复刻家具数量上限无效")?;
        split_furniture(state, reward, limit, |duplicates| {
            entry
                .table("ReplicateTokenItem")
                .filter(|token| {
                    token.str("Id") == Some("REP_COIN")
                        && token.enum_name("Type", ITEM_TYPE_ENUM) == Some("REP_COIN")
                })
                .and_then(|token| token.i64("Count"))
                .and_then(|count| count.checked_mul(duplicates))
                .filter(|count| valid.contains(count))
                .or_internal("复刻家具转换数量无效")
        })
    }
}
pub use replication::{
    duplicate_count, has_furniture_conversion, matching_replication_items,
    positive_replication_exchange, replicate_furniture, replication_entries, split_furniture,
};

pub use dtnext_data::enums::ITEM_TYPE as ITEM_TYPE_ENUM;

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

    // 活动道具模板和旧任务展示行允许零数量或 NONE。实际发放和扣费另行约束。
    pub fn from_record(package: &Package, record: Record<'_>) -> RuleResult<Self> {
        Self::decode(package, record, |id| !id.is_empty()).map_err(|error| {
            let field = match error {
                RewardDecodeError::MissingId => "Id",
                RewardDecodeError::InvalidCount => "Count",
                RewardDecodeError::InvalidType => "Type",
                RewardDecodeError::InvalidRecord => "ItemBundle",
            };
            RuleError::internal(format!("内容包奖励 {}.{field} 无效", record.class_name()))
        })
    }

    fn decode(
        package: &Package,
        record: Record<'_>,
        valid_id: impl FnOnce(&str) -> bool,
    ) -> Result<Self, RewardDecodeError> {
        let id = record.str("Id").filter(|id| valid_id(id)).ok_or(RewardDecodeError::MissingId)?;
        let count = record.int_value("Count").filter(|&n| n >= 0).ok_or(RewardDecodeError::InvalidCount)?;
        let ty = record.enum_value("Type")
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
            .ok_or(RewardDecodeError::InvalidType)?;
        Ok(Self::new(id, count, ty))
    }

    pub fn try_from_record(
        package: &Package,
        record: Record<'_>,
        valid_id: impl FnOnce(&str) -> bool,
    ) -> Result<Self, RewardDecodeError> {
        let bundle = Self::decode(package, record, valid_id)?;
        if bundle.count == 0 {
            return Err(RewardDecodeError::InvalidCount);
        }
        if bundle.item_type == "NONE" {
            return Err(RewardDecodeError::InvalidType);
        }
        Ok(bundle)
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

    pub fn from_list(package: &Package, list: List<'_>) -> RuleResult<Vec<Self>> {
        (0..list.len())
            .map(|index| {
                let row = list.table(index).or_internal("内容包奖励列表含无效记录")?;
                Self::from_record(package, row)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CharPotent {
    pub delta: i64,
    pub now: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharGetOutcome {
    pub char_inst_id: i64,
    pub char_id: String,
    pub is_new: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub potent: Option<CharPotent>,
    #[serde(rename = "itemGet")]
    pub items: Vec<GrantedItem>,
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
