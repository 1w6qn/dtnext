use dtnext_rules_core::item::{is_consumable_type, status_field};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::ITEM_TABLE;

use super::missions::MissionKind;
use super::{invalid_reward, COIN_ID, COIN_TYPE};

impl MissionKind {
    pub(super) fn rewards(
        self,
        node: &Value,
        package: Option<&Package>,
        limited_open: bool,
    ) -> RuleResult<Vec<RewardBundle>> {
        let mut rewards = NodeRewards {
            package,
            items: Vec::new(),
        };
        let field = match self {
            Self::RunePack => "slotPackRewards",
            Self::Challenge => "rewardList",
            Self::Treasure => {
                rewards.decode(node.get("reward").ok_or_else(invalid_reward)?)?;
                return Ok(rewards.items);
            }
        };
        for entry in node.field_array(field).ok_or_else(invalid_reward)? {
            if !limited_open && entry.field_bool("isTimeLimit") == Some(true) {
                continue;
            }
            let reward = if self == Self::Challenge {
                entry.get("reward").ok_or_else(invalid_reward)?
            } else {
                entry
            };
            rewards.decode(reward)?;
        }
        Ok(rewards.items)
    }
}

struct NodeRewards<'a> {
    package: Option<&'a Package>,
    items: Vec<RewardBundle>,
}

impl NodeRewards<'_> {
    fn decode(&mut self, value: &Value) -> RuleResult {
        let id = value
            .field_str("id")
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(invalid_reward)?;
        let count = value
            .field_i64("count")
            .filter(|count| *count > 0)
            .ok_or_else(invalid_reward)?;
        let ty = match value.get("type") {
            Some(Value::String(name)) => name.as_str(),
            Some(Value::Number(number)) => number
                .as_i64()
                .and_then(|n| self.package?.enum_name(ITEM_TYPE_ENUM, n))
                .ok_or_else(invalid_reward)?,
            _ => return Err(invalid_reward()),
        };
        self.append(RewardBundle::new(id, count, ty), 0)
    }

    fn append(&mut self, reward: RewardBundle, depth: usize) -> RuleResult {
        if depth > 8 || self.items.len() >= 4096 {
            return Err(invalid_reward());
        }
        if reward.item_type == "UNI_COLLECTION" {
            return self.expand_collection(&reward, depth);
        }
        RuleError::internal_if(reward.item_type == "CHAR", "危机合约 V2 暂不支持干员奖励")?;
        if !direct_reward_type(&reward.item_type)
            || ((reward.item_type == COIN_TYPE) != (reward.id == COIN_ID))
        {
            return Err(invalid_reward());
        }
        self.items.push(reward);
        Ok(())
    }

    // 通用发奖会跳过损坏的收藏包条目，任务领取要求整包成功。
    fn expand_collection(&mut self, reward: &RewardBundle, depth: usize) -> RuleResult {
        let package = self.package.ok_or_else(invalid_reward)?;
        let list = package
            .record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
            .and_then(|row| row.list("UniqueItem"))
            .filter(|list| !list.is_empty())
            .ok_or_else(invalid_reward)?;
        for index in 0..list.len() {
            let row = list.table(index).ok_or_else(invalid_reward)?;
            let id = row
                .str("Id")
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(invalid_reward)?;
            let count = row
                .i64("Count")
                .filter(|count| *count > 0)
                .and_then(|count| count.checked_mul(reward.count))
                .ok_or_else(invalid_reward)?;
            let ty = row
                .i64("Type")
                .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
                .ok_or_else(invalid_reward)?;
            self.append(RewardBundle::new(id, count, ty), depth + 1)?;
        }
        Ok(())
    }
}

// 只接受有明确存储语义的类型，避免未知类型落入通用 inventory 分支。
fn direct_reward_type(ty: &str) -> bool {
    status_field(ty).is_some()
        || is_consumable_type(ty)
        || matches!(
            ty,
            COIN_TYPE
                | "MATERIAL"
                | "CARD_EXP"
                | "ACTIVITY_COIN"
                | "ACTIVITY_ITEM"
                | "PLOT_ITEM"
                | "TKT_GACHA_PRSV"
                | "EPGS_COIN"
                | "REP_COIN"
                | "VOUCHER_FULL_POTENTIAL"
                | "SO_CHAR_EXP"
                | "AP_GAMEPLAY"
                | "FURN"
                | "CHAR_SKIN"
                | "HOME_BACKGROUND"
                | "PLAYER_AVATAR"
        )
}
