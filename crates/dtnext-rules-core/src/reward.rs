use crate::prelude::*;
use dtnext_data::List;

pub struct Replication {
    limit: i64,
    vouchers_per_copy: i64,
}

impl Replication {
    pub fn find(
        table: Record<'_>,
        id: &str,
        item_type: &str,
    ) -> RuleResult<Option<Self>> {
        let entries = table.list("ReplicateList").or_internal("复刻兑换清单缺失")?;
        let mut matches = entries.records().filter_map(|row| {
            let item = row.table("Item")?;
            (item.str("Id") == Some(id)).then_some((row, item))
        });
        let Some((row, item)) = matches.next() else { return Ok(None) };
        RuleError::internal_if(matches.next().is_some(), "复刻兑换物品重复")?;
        RuleError::internal_if(
            item.enum_name("Type", ITEM_TYPE_ENUM) != Some(item_type),
            "复刻兑换物品类型不符",
        )?;
        let limit = item.i64("Count").filter(|&n| n > 0)
            .or_internal("复刻物品持有上限无效")?;
        let vouchers_per_copy = row.table("ReplicateTokenItem")
            .filter(|token| token.str("Id") == Some("REP_COIN")
                && token.enum_name("Type", ITEM_TYPE_ENUM) == Some("REP_COIN"))
            .and_then(|token| token.i64("Count"))
            .filter(|&n| n > 0)
            .or_internal("复刻情报凭证配置无效")?;
        Ok(Some(Self { limit, vouchers_per_copy }))
    }

    fn vouchers(&self, copies: i64) -> RuleResult<RewardBundle> {
        let count = self.vouchers_per_copy.checked_mul(copies)
            .filter(|&n| (1..=i64::from(i32::MAX)).contains(&n))
            .or_internal("复刻情报凭证数量无效")?;
        Ok(RewardBundle::new("REP_COIN", count, "REP_COIN"))
    }
}

/// 同一批可能多次抽中同一件家具。发放前先扣掉本批已占用的份额。
pub fn replicate_rewards(
    state: &mut PlayerState,
    package: &Package,
    edition: &str,
    rewards: Vec<RewardBundle>,
) -> RuleResult<Vec<RewardBundle>> {
    if !rewards.iter().any(|reward| matches!(reward.item_type.as_str(), "FURN" | "CHAR_SKIN")) {
        return Ok(rewards);
    }
    let Some(table) = package.replication(edition) else {
        RuleError::internal_if(
            package.activity_info(edition).and_then(|row| row.bool("IsReplicate")) == Some(true),
            "复刻活动缺少兑换表",
        )?;
        return Ok(rewards);
    };
    let mut remaining = std::collections::BTreeMap::new();
    let mut result = Vec::with_capacity(rewards.len());
    for mut reward in rewards {
        if !matches!(reward.item_type.as_str(), "FURN" | "CHAR_SKIN") {
            result.push(reward);
            continue;
        }
        let Some(rule) = Replication::find(table, &reward.id, &reward.item_type)? else {
            result.push(reward);
            continue;
        };
        RuleError::internal_if(reward.count <= 0, "复刻奖励数量无效")?;
        let available = remaining.entry(reward.id.clone()).or_insert_with(|| {
            let owned = if reward.item_type == "FURN" {
                state.furniture_count(&reward.id)
            } else {
                i64::from(state.owns_skin(&reward.id))
            };
            (rule.limit - owned).max(0)
        });
        let keep = reward.count.min(*available);
        let duplicates = reward.count - keep;
        if keep > 0 {
            *available -= keep;
            reward.count = keep;
            result.push(reward);
        }
        if duplicates > 0 {
            result.push(rule.vouchers(duplicates)?);
        }
    }
    Ok(result)
}

pub use dtnext_data::enums::ITEM_TYPE as ITEM_TYPE_ENUM;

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
    pub fn to_json(&self) -> Value {
        json!(self)
    }

    pub fn new(id: impl Into<String>, count: i64, item_type: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            count,
            item_type: item_type.into(),
        }
    }

    // 无仓库分类的礼包在领取时展开，消耗类礼包保留给玩家手动使用。
    pub fn opens_on_grant(&self, package: Option<&Package>) -> RuleResult<bool> {
        match self.item_type.as_str() {
            "UNI_COLLECTION" => Ok(true),
            "ITEM_PACK" => {
                let item = package.and_then(|pkg| pkg.item(&self.id))
                    .filter(|row| row.enum_name("ItemType", ITEM_TYPE_ENUM) == Some("ITEM_PACK"))
                    .or_internal("礼包缺少物品定义或类型不符")?;
                match item.enum_name("ClassifyType", dtnext_data::enums::ITEM_CLASSIFY_TYPE) {
                    Some("NONE") => Ok(true),
                    Some("CONSUME") => Ok(false),
                    _ => Err(RuleError::internal("礼包仓库分类无效")),
                }
            }
            _ => Ok(false),
        }
    }

    pub fn stores_consumable(&self, package: &Package) -> RuleResult<bool> {
        Ok(crate::item::is_consumable_type(&self.item_type) && !self.opens_on_grant(Some(package))?)
    }

    pub fn unpack(&self, package: &Package) -> RuleResult<Vec<Self>> {
        let (pack, key, contents) = match self.item_type.as_str() {
            "ITEM_PACK" => (package.item_pack(&self.id), "PackId", "Content"),
            "UNI_COLLECTION" => (package.collection_info(&self.id), "UniCollectionItemId", "UniqueItem"),
            _ => return Err(RuleError::internal("当前物品不是礼包")),
        };
        let list = pack
            .filter(|row| row.str(key) == Some(self.id.as_str()))
            .and_then(|row| row.list(contents))
            .filter(|list| !list.is_empty())
            .ok_or_else(|| RuleError::internal(format!("礼包 {} 内容缺失或无效", self.id)))?;
        let mut items = Self::try_from_list(package, list)
            .map_err(|error| RuleError::internal(format!("礼包 {} 条目无效 {error:?}", self.id)))?;
        for item in &mut items {
            item.count = item.count.checked_mul(self.count)
                .filter(|&count| count > 0)
                .or_internal("礼包产出数量无效或溢出")?;
        }
        Ok(items)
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
        let count = record.i64("Count").filter(|&n| n >= 0).ok_or(RewardDecodeError::InvalidCount)?;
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
    pub items: Vec<RewardBundle>,
}

#[derive(Debug, Clone, Default)]
pub struct GrantOutcome {
    pub items: Vec<RewardBundle>,
    pub reward_items: Vec<serde_json::Value>,
}

/// 按类型和 ID 合并，保留首次出现的顺序。
pub fn merge_item(dst: &mut Vec<RewardBundle>, item: RewardBundle) {
    if let Some(existing) = dst.iter_mut().find(|d| d.id == item.id && d.item_type == item.item_type) {
        existing.count = existing.count.saturating_add(item.count);
    } else {
        dst.push(item);
    }
}

pub fn merge_items(dst: &mut Vec<RewardBundle>, src: Vec<RewardBundle>) {
    for item in src {
        merge_item(dst, item);
    }
}
