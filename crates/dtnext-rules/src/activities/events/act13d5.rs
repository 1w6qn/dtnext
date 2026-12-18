//! 玛莉娅·临光的两期活动，共用关卡进度，各自保存新闻与证券。

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{self, stage_cleared as passed};
use crate::activities::shared::tables::dictionary;
use crate::act9d0::{detail, refresh_news, TYPE};
use dtnext_rules_core::stage::{COMPLETE_STATE, StandardBattleStage};
use crate::RuleError;

pub(crate) use dtnext_rules_core::activity::act13d5::{ORIGINAL, RERUN, edition_at};
use dtnext_rules_core::activity::act13d5::{ORIGINAL_SHOP, RERUN_SHOP, RERUN_TOKEN, TOKEN};

pub(crate) const MEDAL_TEMPLATE: &str = "ActivityCasimirReadNews";
const MAIN_ENTRY: &str = "main_01-10";
const RETRO: &str = "permanent_sidestory_6_Maria_Nearl";

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(crate) fn unlocked(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

fn favor_chars(detail: Record<'_>, now: i64) -> Vec<&str> {
    if detail
        .list("FavorUpList")
        .is_some_and(|entries| !entries.is_empty())
    {
        return dictionary(detail, "FavorUpList")
            .filter(|(_, entry)| {
                let start = entry.i64("DisplayStartTime").unwrap_or(0);
                let end = entry.i64("DisplayEndTime").unwrap_or(0);
                now >= start && (end <= 0 || now <= end)
            })
            .map(|(key, entry)| entry.str("CharId").unwrap_or(key))
            .collect();
    }
    // 两期客户端表均未列出信赖名单，按当期公告补充加成干员。
    vec![
        "char_265_sophia",
        "char_423_blemsh",
        "char_346_aosta",
        "char_381_bubble",
    ]
}

fn refresh_state(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    detail: Record<'_>,
) -> Result<(), RuleError> {
    let coin_path = ["activity", TYPE, id, "coin"];
    let shop_id = package
        .record(TABLE, "BasicInfo", id)
        .and_then(|row| row.str("TemplateShopId"));
    let coin = shop_id
        .and_then(|shop| state.get_i64(&["tshop", shop, "coin"]))
        .or_else(|| state.get_i64(&coin_path))
        .unwrap_or(0);
    if let Some(shop) = shop_id {
        if coin > 0 && !state.contains(&["tshop", shop, "coin"]) {
            state.set_i64(&["tshop", shop, "coin"], coin)?;
        }
    }
    state.set_i64(&coin_path, coin)?;
    let active_favor = if edition_at(package, now, false) == Some(id) {
        favor_chars(detail, now)
    } else {
        Vec::new()
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(active_favor))?;
    let campaign = ["activity", TYPE, id, "campaignCnt"];
    state.set_if_missing(&campaign, || json!(0))?;

    refresh_news(state, id, detail)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(id) = edition_at(package, now, true) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    if let Some(detail) = detail(package, id) {
        refresh_state(state, package, now, id, detail)?;
        crate::activities::missions::refresh_act13d5_missions(state, package, now)?;
    }
    Ok(())
}

pub(crate) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> Result<(), RuleError> {
    if stage == MAIN_ENTRY {
        return refresh(state, package, now);
    }
    if stage.starts_with("act13d5_") {
        if let Some(id) = edition_at(package, now, true) {
            if let Some(detail) = detail(package, id) {
                refresh_state(state, package, now, id, detail)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage.starts_with("act13d5_") {
        return None;
    }
    let stage = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?;
    if let Some(id) = edition_at(package, now, false) {
        let zone = stage.str("ZoneId")?.rsplit_once('_')?.1;
        let zone = package.record("zone_table", "ZoneValidInfo", &format!("{id}_{zone}"))?;
        return Some((zone.i64("StartTs")?..=zone.i64("EndTs")?).contains(&now));
    }
    Some(retro_stage(package, stage.str("StageId")?, now))
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage.starts_with("act13d5_")
        && edition_at(package, now, false).is_none()
        && package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage).is_some()
        && sidestory::archive_open(package, RETRO, now)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage.starts_with("act13d5_")
        || (unlocked(state)
            && (!retro_stage(package, stage, now)
                || retro::block_open(state, RETRO)))
}

/// 复刻的多件限定奖励逐件检查持有上限，超出的数量换成情报凭证。
pub(crate) fn rerun_rewards(
    package: &Package,
    state: &mut PlayerState,
    mut reward: RewardBundle,
) -> Vec<RewardBundle> {
    let owned = match reward.item_type.as_str() {
        "FURN" => state.get_i64(&["building", "furniture", &reward.id, "count"]),
        "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", &reward.id]),
        _ => return vec![reward],
    }
    .unwrap_or_default()
    .max(0);
    let Some((limit, unit_value)) =
        dtnext_rules_core::reward::positive_replication_exchange(package, RERUN, &reward.id)
    else {
        return vec![reward];
    };
    let duplicates = dtnext_rules_core::reward::duplicate_count(reward.count, owned, limit);
    let Some(intel) = duplicates
        .checked_mul(unit_value)
        .filter(|value| *value > 0)
    else {
        return vec![reward];
    };
    let mut rewards = Vec::new();
    reward.count -= duplicates;
    if reward.count > 0 {
        rewards.push(reward);
    }
    rewards.push(RewardBundle::new("REP_COIN", intel, "REP_COIN"));
    rewards
}

fn is_securities(id: &str) -> bool {
    matches!(id, TOKEN | RERUN_TOKEN)
}

pub(crate) fn grant_securities(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (id, shop) = match reward.id.as_str() {
        TOKEN => (ORIGINAL, ORIGINAL_SHOP),
        RERUN_TOKEN => (RERUN, RERUN_SHOP),
        _ => return Ok(false),
    };
    ShopCoin::new(shop, ["activity", TYPE, id, "coin"])
        .credit_mirrors(state, reward.count)?;
    Ok(true)
}

pub(crate) fn adjust_drops(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    victory: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(code) = stage.stage_id.strip_prefix("act13d5_") else {
        return;
    };
    sidestory::battle::clear_currency(first, normal, is_securities);
    let Some(id) = edition_at(package, now, false) else {
        return;
    };
    let Some(token) = detail(package, id).and_then(|row| row.str("TokenItemId")) else {
        return;
    };

    if victory == COMPLETE_STATE {
        if let Some(count) = crate::act9d0::first_coin_count(id, &stage.stage_id) {
            first.push(RewardBundle::new(token, count, "ACTIVITY_ITEM"));
        }
    }
    let regular = if matches!(code, "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08") {
        stage.ap_cost
    } else {
        0
    };
    let regular = match victory {
        COMPLETE_STATE => regular,
        2 => regular / 2,
        _ => 0,
    };
    if regular > 0 {
        normal.push(RewardBundle::new(token, regular, "ACTIVITY_ITEM"));
    }
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> Vec<&'a str> {
    if !stage.starts_with("act13d5_") {
        return Vec::new();
    }
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(id) = edition_at(package, now, false) else {
        return Vec::new();
    };
    detail(package, id).map_or_else(Vec::new, |detail| favor_chars(detail, now))
}
