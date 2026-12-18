//! 故事集的入口、关卡归属、作战窗口和代币入账。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;

use super::stage_cleared;
use super::tables::{detail_list, first_detail};
use super::wallet::{ActivityMirror, ActivityWallet, WalletInit};
use super::window::ActivityPeriod;
use crate::reward::RewardBundle;
use crate::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE};
use crate::RuleError;

pub mod legacy;

pub const TYPE: &str = "MINISTORY";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const LEGACY_IDS: [&str; 3] = ["act4d0", "act6d5", "act7d5"];
const DETAILS: &str = "DefaultMiniStoryData";

pub fn entered(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}

pub fn modern_basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let basic = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
    (package.enum_name(ACTIVITY_ENUM, basic.i64("Type")?)? == TYPE).then_some(basic)
}

pub fn detail_rows(package: &Package) -> impl Iterator<Item = Record<'_>> {
    detail_list(package, DETAILS).into_iter().flat_map(List::records)
}

pub fn modern_token<'a>(package: &'a Package, id: &str) -> Option<&'a str> {
    first_detail(package, DETAILS, id)?.str("TokenItemId")
}

pub fn legacy_detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    if !LEGACY_IDS.contains(&id) {
        return None;
    }
    first_detail(package, "TypeAct4d0Data", id)
}

pub fn stage_activity(stage: &str) -> Option<&str> {
    let (id, _) = stage.split_once('_')?;
    id.starts_with("act").then_some(id)
}

fn legacy_stage(package: &Package, id: &str, stage: &str) -> bool {
    // 旧故事集的 StageInfo 只列普通关卡，突袭沿用普通关卡的归属。
    let normal = stage.strip_suffix("#f#").unwrap_or(stage);
    legacy_detail(package, id).is_some_and(|activity| {
        activity
            .records("StageInfo")
            .any(|row| row.str("StageId") == Some(normal))
    })
}

pub fn stage_belongs(package: &Package, stage: &str) -> bool {
    stage_activity(stage).is_some_and(|id| {
        modern_basic(package, id).is_some() || legacy_stage(package, id, stage)
    })
}

pub fn stage_gate(package: &Package, stage: &str, now: i64) -> Option<bool> {
    let id = stage_activity(stage)?;
    if legacy_stage(package, id, stage) {
        return Some(ActivityPeriod::Play.is_open_with_positive_start(package, id, now));
    }
    let basic = modern_basic(package, id)?;
    if !ActivityPeriod::Play.contains_with_positive_start(basic, now) {
        return Some(false);
    }
    let validity = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage);
    Some(validity.is_none_or(|window| {
        window.i64("StartTs").is_none_or(|start| now >= start)
            && window.i64("EndTs").is_none_or(|end| end <= 0 || now <= end)
    }))
}

pub fn wallet<'a>(id: &'a str, shop: &'a str, token: &'a str) -> ActivityWallet<'a> {
    ActivityWallet {
        shop,
        token,
        activity_coin: ["activity", TYPE, id, "coin"],
        mirror: ActivityMirror::Always,
        init: WalletInit::FillMissingFields,
        invalid_balance: "故事集商店余额无效",
    }
}

pub enum ShopAccess<'a> {
    Unrelated,
    Closed,
    Open(&'a str),
}

pub fn prepare_shop<'a>(
    state: &mut PlayerState,
    package: &Package,
    shop: &'a str,
    now: i64,
) -> Result<ShopAccess<'a>, RuleError> {
    let Some(id) = shop.strip_prefix("shop_") else {
        return Ok(ShopAccess::Unrelated);
    };
    let Some(basic) = modern_basic(package, id) else {
        return Ok(ShopAccess::Unrelated);
    };
    if basic.str("TemplateShopId") != Some(shop) {
        return Ok(ShopAccess::Unrelated);
    }
    if !entered(state) || !ActivityPeriod::Claim.contains_with_positive_start(basic, now) {
        return Ok(ShopAccess::Closed);
    }
    let token = modern_token(package, id)
        .ok_or_else(|| RuleError::internal("故事集代币配置缺失"))?;
    wallet(id, shop, token).credit(state, 0)?;
    Ok(ShopAccess::Open(id))
}

fn wallet_for_token<'a>(package: &'a Package, token: &'a str) -> Option<ActivityWallet<'a>> {
    let id = stage_activity(token)?;
    let shop = modern_basic(package, id)?.str("TemplateShopId")?;
    (modern_token(package, id)? == token).then(|| wallet(id, shop, token))
}

pub fn grant_currency(
    state: &mut PlayerState,
    package: Option<&Package>,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if let Some(wallet) = package.and_then(|pkg| wallet_for_token(pkg, &reward.id)) {
        wallet.credit(state, reward.count)?;
        return Ok(true);
    }
    // 旧故事集按固定物品 ID 识别，即使没有内容包也要累计点数。
    legacy::grant_currency(state, reward)
}
