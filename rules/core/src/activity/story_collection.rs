pub use super::{main_entry_cleared as entered, MAIN_ENTRY};
use super::tables::{detail_list, first_detail};
use super::wallet::{ActivityMirror, ActivityWallet, WalletInit};
use super::window::ActivityPeriod;
use crate::prelude::*;
use crate::reward::RewardBundle;
use dtnext_data::List;

pub mod legacy {
    use crate::prelude::*;
    use crate::reward::RewardBundle;

    pub const PARTITION: &str = "TYPE_ACT4D0";

    pub fn init(state: &mut PlayerState, id: &str) -> RuleResult {
        let root = ["activity", PARTITION, id];
        if !state.get(&root).is_some_and(|entry| entry.is_object()) {
            state.set_value(
                &root,
                json!({ "milestone": { "point": 0, "rewards": {} }, "story": {} }),
            )?;
            return Ok(());
        }
        let point = ["activity", PARTITION, id, "milestone", "point"];
        if state.get_i64(&point).is_none() {
            state.set_i64(&point, 0)?;
        }
        for path in [
            &["activity", PARTITION, id, "milestone", "rewards"][..],
            &["activity", PARTITION, id, "story"][..],
        ] {
            if !state.get(path).is_some_and(|entry| entry.is_object()) {
                state.set_value(path, json!({}))?;
            }
        }
        Ok(())
    }

    pub fn point_total(state: &mut PlayerState, id: &str) -> i64 {
        state.get_i64_or_zero(&["activity", PARTITION, id, "milestone", "point"])
    }

    pub fn currency_activity(item_id: &str) -> Option<&'static str> {
        match item_id {
            "act4d0_intelligencepoint" => Some("act4d0"),
            "act6d5_point_firecracker" => Some("act6d5"),
            "act7d5_point_coupon" => Some("act7d5"),
            _ => None,
        }
    }

    pub(super) fn grant_currency(
        state: &mut PlayerState,
        reward: &RewardBundle,
    ) -> RuleResult<bool> {
        let id = some_or!(currency_activity(&reward.id), return Ok(false));
        init(state, id)?;
        let total = point_total(state, id)
            .saturating_add(reward.count)
            .min(i64::from(i32::MAX));
        state.set_i64(&["activity", PARTITION, id, "milestone", "point"], total)?;
        Ok(true)
    }
}

pub const TYPE: &str = "MINISTORY";
pub const LEGACY_IDS: [&str; 3] = ["act4d0", "act6d5", "act7d5"];
const DETAILS: &str = "DefaultMiniStoryData";

pub fn modern_basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    super::tables::verified_basic(package, id, TYPE)
}

pub fn detail_rows(package: &Package) -> impl Iterator<Item = Record<'_>> {
    detail_list(package, DETAILS)
        .into_iter()
        .flat_map(List::records)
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
    stage_activity(stage)
        .is_some_and(|id| modern_basic(package, id).is_some() || legacy_stage(package, id, stage))
}

// 掉落展示只区分首次通过与三星，未标数量。前三期据同期攻略与 Terra Wiki 逐关核对，其余取 PRTS。
pub fn first_coin(package: &Package, stage: &str, item: &str) -> Option<i64> {
    let id = stage_activity(stage)?;
    if stage_activity(item) != Some(id)
        || (legacy::currency_activity(item) != Some(id) && modern_token(package, id) != Some(item))
    {
        return None;
    }
    let (_, suffix) = stage.split_once('_')?;
    if id == "act9mini" && suffix == "05#f#" {
        return Some(60);
    }
    let number = suffix.trim_end_matches("#f#").parse::<usize>().ok()?;
    let amounts: &[i64] = match id {
        "act4d0" => &[20, 30, 40, 50, 60],
        "act6d5" => &[10, 20, 30, 30, 40, 40, 40, 50],
        "act7d5" => &[10, 20, 30, 40, 50, 50],
        "act10d5" => &[20, 20, 30, 30, 40, 40, 50],
        "act7mini" => &[30, 30, 40, 40, 60],
        "act8mini" => &[30, 30, 40, 40, 50, 50, 60],
        "act9mini" => &[30, 30, 40, 50, 50, 70],
        "act10mini" => &[20, 20, 30, 30, 40, 40, 50, 50, 50, 50],
        "act13d0" | "act15d5" | "act11mini" | "act12mini" | "act13mini" | "act14mini"
        | "act15mini" | "act16mini" | "act17mini" | "act18mini" | "act19mini" | "act20mini"
        | "act21mini" => &[20, 20, 30, 30, 40, 40, 50, 50],
        _ => return None,
    };
    amounts.get(number.checked_sub(1)?).copied()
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
    let validity = package.stage_valid_info(stage);
    Some(validity.is_none_or(|window| {
        window.i64("StartTs").is_some_and(|start| now >= start)
            && window.i64("EndTs").is_some_and(|end| end <= 0 || now <= end)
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
) -> RuleResult<ShopAccess<'a>> {
    let id = some_or!(shop.strip_prefix("shop_"), return Ok(ShopAccess::Unrelated));
    let basic = some_or!(modern_basic(package, id), return Ok(ShopAccess::Unrelated));
    if basic.str("TemplateShopId") != Some(shop) {
        return Ok(ShopAccess::Unrelated);
    }
    if !entered(state) || !ActivityPeriod::Claim.contains_with_positive_start(basic, now) {
        return Ok(ShopAccess::Closed);
    }
    let token = modern_token(package, id).or_internal("故事集代币配置缺失")?;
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
) -> RuleResult<bool> {
    if let Some(wallet) = package.and_then(|pkg| wallet_for_token(pkg, &reward.id)) {
        wallet.credit(state, reward.count)?;
        return Ok(true);
    }
    // 旧故事集按固定物品 ID 识别，即使没有内容包也要累计点数。
    legacy::grant_currency(state, reward)
}
