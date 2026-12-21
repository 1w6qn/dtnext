use super::catalog::{furniture, material, shop_groups, Fields, Group, Offer};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE, ITEM_TABLE};
use crate::grant::grant_activity_rewards;

pub(super) const EP15_SHOP: &str = "shop_act2mainss";
const EP15: &str = "act2mainss";
const AP_SAMPLE: &str = "ap_supply_lt_010";

// 离解复合首开货单由 PRTS 库存及价格表恢复，商品编号按货单顺序并与历史购买记录对照。
const GOLD: &[Offer] = &[
    ("char_378_asbest@whirlwind#3", "CHAR_SKIN", 1, 500, 1),
    ("tm_mainline_1", "HOME_THEME", 1, 500, 1),
    (AP_SAMPLE, "AP_SUPPLY", 1, 7, 20),
    material("mod_unlock_token", 100, 2),
    material("30155", 200, 2),
    material("31034", 75, 3),
    material("30104", 65, 3),
    furniture("furni_kaltsroom_ceilinglight_01", 60),
    furniture("furni_kaltsroom_carpet_01", 80),
    furniture("furni_kaltsroom_sample_02", 110),
    furniture("furni_kaltsroom_display_01", 125),
    furniture("furni_kaltsroom_sample_01", 125),
    furniture("furni_kaltsroom_cabinet_01", 180),
];
const PURPLE: &[Offer] = &[
    material("mod_update_token_2", 30, 8),
    material("mod_update_token_1", 10, 40),
    material("30063", 25, 5),
    material("31083", 25, 5),
    material("31053", 20, 5),
    ("4001", "GOLD", 2000, 5, 20),
    ("2004", "CARD_EXP", 1, 5, 10),
    ("2003", "CARD_EXP", 2, 5, 20),
    material("3303", 6, 10),
    ("3302", "MATERIAL", 2, 6, 20),
    material("30012", 3, 10),
    material("30032", 4, 10),
    material("30042", 6, 10),
    ("3401", "MATERIAL", 10, 4, 20),
];
const UNLIMITED: &[Offer] = &[
    ("itempack_main_1", "ITEM_PACK", 1, 100, -1),
    material("30073", 50, -1),
    ("4001", "GOLD", 10, 1, -1),
];

pub(super) fn ep15_catalog() -> Value {
    let groups = [GOLD, PURPLE, UNLIMITED].map(Group::new);
    let mut groups = shop_groups(EP15, None, &groups, Fields::Compact);
    for (index, group) in groups.values_mut().enumerate() {
        group["bkgIconId"] = json!((index == 2).then_some("mainss_exclusive"));
    }
    super::normalize_shop(
        EP15_SHOP,
        &json!({
            "shopId": EP15_SHOP,
            "shopName": "可露希尔仓库",
            "type": "SHOP_RARITY_GROUP",
            "price": {"id": "act2mainss_token", "type": "ACTIVITY_ITEM", "count": 1},
            "iconColorCodes": "ca8d43",
            "buttonColorCodes": "ca8d43",
            "startTime": 1_743_998_400,
            "endTime": 1_745_783_999,
            "shopGroup": groups,
        }),
    )
}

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
