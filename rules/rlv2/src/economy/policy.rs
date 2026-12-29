//! Static composition only; amounts remain in native data or the existing local policy.
use dtnext_rules_core::prelude::*;
use crate::{runtime::profile::Topic, shop, trader, recruit};

pub(crate) struct EconomyRules {
    pub shop: shop::MerchantRules,
    pub bank: trader::BankRules,
    pub recruit: recruit::RecruitRules,
    pub wallet: super::WalletRules,
}
pub(crate) fn of(theme:&str)->Option<&'static EconomyRules> {
    Topic::parse(theme).map(|topic|topic.profile().economy)
}
pub(crate) fn require(theme:&str)->RuleResult<&'static EconomyRules> {
    of(theme).or_bad_request("当前主题没有集成战略经济规则")
}
pub(crate) static ROGUE_1:EconomyRules=EconomyRules{shop:shop::SHOP_1,bank:trader::BANK_1,recruit:recruit::RECRUIT_1,wallet:super::WALLET_1};
pub(crate) static ROGUE_2:EconomyRules=EconomyRules{shop:shop::SHOP_2,bank:trader::BANK_2,recruit:recruit::RECRUIT_2,wallet:super::WALLET_2};
pub(crate) static ROGUE_3:EconomyRules=EconomyRules{shop:shop::SHOP_3,bank:trader::BANK_3,recruit:recruit::RECRUIT_3,wallet:super::WALLET_3};
pub(crate) static ROGUE_4:EconomyRules=EconomyRules{shop:shop::SHOP_4,bank:trader::BANK_4,recruit:recruit::RECRUIT_4,wallet:super::WALLET_4};
pub(crate) static ROGUE_5:EconomyRules=EconomyRules{shop:shop::SHOP_5,bank:trader::BANK_5,recruit:recruit::RECRUIT_5,wallet:super::WALLET_5};
pub(crate) static ROGUE_6:EconomyRules=EconomyRules{shop:shop::SHOP_6,bank:trader::BANK_6,recruit:recruit::RECRUIT_6,wallet:super::WALLET_6};
