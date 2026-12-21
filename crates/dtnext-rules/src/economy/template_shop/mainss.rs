use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE, ITEM_TABLE};
use crate::grant::grant_activity_rewards;

pub(super) const EP15_SHOP: &str = "shop_act2mainss";
const EP15: &str = "act2mainss";
const AP_SAMPLE: &str = "ap_supply_lt_010";

pub(super) struct ShopRewards {
    activity: &'static str,
    pack: &'static str,
    supply: &'static str,
    ap_expiry: i64,
}

impl ShopRewards {
    pub(super) fn for_shop(shop: &str) -> Option<Self> {
        // 三期小样实际有效期取各自活动货单所载日期，与商店关停时间不同。
        let (activity, pack, supply, ap_expiry) = match shop {
            EP15_SHOP => (EP15, "itempack_main_1", "randomMaterial_11", 1_746_388_799),
            "shop_act3mainss" => (
                "act3mainss",
                "itempack_main_2",
                "randomMaterial_12",
                1_762_718_399,
            ),
            "shop_act4mainss" => (
                "act4mainss",
                "itempack_main_3",
                "randomMaterial_13",
                1_780_257_599,
            ),
            _ => return None,
        };
        Some(Self {
            activity,
            pack,
            supply,
            ap_expiry,
        })
    }

    pub(super) fn owned(&self, state: &mut PlayerState, reward: &RewardBundle) -> bool {
        match reward.item_type.as_str() {
            "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", &reward.id]),
            "HOME_THEME" => state.get_i64(&["homeTheme", "themes", &reward.id, "unlock"]),
            _ => None,
        }
        .is_some_and(|value| value > 0)
    }

    pub(super) fn grant(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> RuleResult<Option<Vec<GrantedItem>>> {
        let rewards = match (reward.item_type.as_str(), reward.id.as_str()) {
            ("HOME_THEME", "tm_mainline_1") if self.activity == EP15 && reward.count == 1 => {
                let themes = package
                    .root_record(
                        DISPLAY_META_TABLE,
                        DISPLAY_META_CLASS,
                    )
                    .and_then(|root| root.table("HomeBackgroundData"))
                    .and_then(|root| root.list("ThemeList"));
                if !themes.is_some_and(|themes| {
                    (0..themes.len()).any(|index| {
                        themes.table(index).and_then(|row| row.str("Id"))
                            == Some(reward.id.as_str())
                    })
                }) {
                    return Err(RuleError::internal("离解复合商店界面主题配置缺失"));
                }
                state.set_i64(&["homeTheme", "themes", &reward.id, "unlock"], now)?;
                return Ok(Some(vec![GrantedItem {
                    id: reward.id.clone(),
                    ty: reward.item_type.clone(),
                    count: reward.count,
                }]));
            }
            ("AP_SUPPLY", AP_SAMPLE) => vec![reward.clone()],
            ("ITEM_PACK", id) if id == self.pack => {
                // 这三种礼包在内容包中没有仓库分类。兑换时按配置展开到可用的物品实例。
                let items = dtnext_rules_core::item::pack_rewards(package, id, reward.count);
                if items.len() != 2
                    || !items
                        .iter()
                        .any(|item| item.id == AP_SAMPLE && item.ty == "AP_SUPPLY")
                    || !items
                        .iter()
                        .any(|item| item.id == self.supply && item.ty == "VOUCHER_MGACHA")
                {
                    return Err(RuleError::internal("主题曲商店补给箱配置无效"));
                }
                items
                    .into_iter()
                    .map(|item| RewardBundle::new(item.id, item.count, item.ty))
                    .collect()
            }
            _ => return Ok(None),
        };
        let valid_ap_sample = package
            .record(ITEM_TABLE, "ApSupplies", AP_SAMPLE)
            .is_some_and(|supply| {
                supply.bool("HasTs") == Some(true) && supply.i64("Ap").is_some_and(|ap| ap > 0)
            });
        RuleError::internal_if(!valid_ap_sample, "主题曲商店应急理智小样配置无效")?;
        let expiries = json!({(AP_SAMPLE): self.ap_expiry});
        grant_activity_rewards(
            state,
            package,
            now,
            self.activity,
            &rewards,
            Some(&expiries),
        )
        .map(Some)
    }
}
