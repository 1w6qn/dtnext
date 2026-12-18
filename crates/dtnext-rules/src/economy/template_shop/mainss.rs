use dtnext_data::Package;
use dtnext_rules_core::tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE, ITEM_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::grant::grant_activity_rewards;
use crate::{GrantedItem, RuleError};

pub(super) const EP15_SHOP: &str = "shop_act2mainss";
const EP15: &str = "act2mainss";
const AP_SAMPLE: &str = "ap_supply_lt_010";

// 离解复合首开货单由 PRTS 库存及价格表恢复，商品编号按货单顺序并与历史购买记录对照。
// 每行依次为物品 ID、类型、单份数量、单价和库存，-1 代表不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);
const GOLD: &[Offer] = &[
    ("char_378_asbest@whirlwind#3", "CHAR_SKIN", 1, 500, 1),
    ("tm_mainline_1", "HOME_THEME", 1, 500, 1),
    (AP_SAMPLE, "AP_SUPPLY", 1, 7, 20),
    ("mod_unlock_token", "MATERIAL", 1, 100, 2),
    ("30155", "MATERIAL", 1, 200, 2),
    ("31034", "MATERIAL", 1, 75, 3),
    ("30104", "MATERIAL", 1, 65, 3),
    ("furni_kaltsroom_ceilinglight_01", "FURN", 1, 60, 1),
    ("furni_kaltsroom_carpet_01", "FURN", 1, 80, 1),
    ("furni_kaltsroom_sample_02", "FURN", 1, 110, 1),
    ("furni_kaltsroom_display_01", "FURN", 1, 125, 1),
    ("furni_kaltsroom_sample_01", "FURN", 1, 125, 1),
    ("furni_kaltsroom_cabinet_01", "FURN", 1, 180, 1),
];
const PURPLE: &[Offer] = &[
    ("mod_update_token_2", "MATERIAL", 1, 30, 8),
    ("mod_update_token_1", "MATERIAL", 1, 10, 40),
    ("30063", "MATERIAL", 1, 25, 5),
    ("31083", "MATERIAL", 1, 25, 5),
    ("31053", "MATERIAL", 1, 20, 5),
    ("4001", "GOLD", 2000, 5, 20),
    ("2004", "CARD_EXP", 1, 5, 10),
    ("2003", "CARD_EXP", 2, 5, 20),
    ("3303", "MATERIAL", 1, 6, 10),
    ("3302", "MATERIAL", 2, 6, 20),
    ("30012", "MATERIAL", 1, 3, 10),
    ("30032", "MATERIAL", 1, 4, 10),
    ("30042", "MATERIAL", 1, 6, 10),
    ("3401", "MATERIAL", 10, 4, 20),
];
const UNLIMITED: &[Offer] = &[
    ("itempack_main_1", "ITEM_PACK", 1, 100, -1),
    ("30073", "MATERIAL", 1, 50, -1),
    ("4001", "GOLD", 10, 1, -1),
];

pub(super) fn ep15_catalog() -> Value {
    let mut number = 0;
    let groups: Vec<_> = [GOLD, PURPLE, UNLIMITED]
        .into_iter()
        .enumerate()
        .map(|(index, offers)| {
            let group = index + 1;
            let goods: Vec<_> = offers
                .iter()
                .map(|&(id, ty, count, price, stock)| {
                    number += 1;
                    json!({
                        "goodId": format!("{EP15}_{number}"),
                        "sortId": number,
                        "goodType": "NORMAL",
                        "item": {"id": id, "type": ty, "count": count},
                        "price": price,
                        "availCount": stock,
                    })
                })
                .collect();
            json!({
                "shopGroupId": format!("{EP15}_tag_{group}"),
                "sortId": group,
                "bkgIconId": (group == 3).then_some("mainss_exclusive"),
                "shopGood": goods,
            })
        })
        .collect();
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
    ) -> Result<Option<Vec<GrantedItem>>, RuleError> {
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
        if !valid_ap_sample {
            return Err(RuleError::internal("主题曲商店应急理智小样配置无效"));
        }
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
