use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::battle::{StandardBattleStage, COMPLETE_STATE};
use crate::{RewardBundle, RuleError};

use super::{content, ORIGINAL, RERUN, TYPE};

pub(crate) const ORIGINAL_SHOP: &str = "shop_act27side";
pub(crate) const RERUN_SHOP: &str = "shop_act27sre";
const ORIGINAL_COIN: &str = "act27side_token_fur";
const RERUN_COIN: &str = "act27side_token_fur_rep_1";
const RETRO: &str = "permanent_sidestory_21_so_Long_Adele";

pub(crate) const FAVOR: [&str; 4] = [
    "char_1016_agoat2",
    "char_1033_swire2",
    "char_488_buildr",
    "char_4106_bryota",
];

pub(crate) fn edition(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    content::edition(package, now, rewards)
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    super::passed(state, super::MAIN_ENTRY)
}

pub(crate) fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act27side_")
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && edition(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
        && package.record("retro_table", "StageList", stage).is_some()
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(id) = edition(package, now, false) else {
        return Some(retro_stage(package, stage, now));
    };
    let zone = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        })
        .and_then(|suffix| package.record("zone_table", "ZoneValidInfo", &format!("{id}{suffix}")));
    Some(zone.is_some_and(|row| {
        matches!(
            (row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now)
        )
    }))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    if !stage_belongs(stage) {
        return true;
    }
    if retro_stage(package, stage, now) {
        return state
            .get(&["retro", "block", RETRO, "open"])
            .is_some_and(|open| open.as_bool() == Some(true) || open.as_i64() == Some(1));
    }
    entered(state)
}

pub(crate) fn apply_original_challenge(
    package: &Package,
    now: i64,
    stage: &mut StandardBattleStage,
) {
    if stage_belongs(&stage.stage_id)
        && stage.stage_id.ends_with("#f#")
        && edition(package, now, false) == Some(ORIGINAL)
    {
        // 2023 首开 StageTable 的突袭返还和普通通关信赖均为一半理智。
        stage.ap_fail_return = stage.ap_cost / 2;
        stage.pass_favor = stage.ap_cost / 2;
    }
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (id, shop) = match reward.id.as_str() {
        ORIGINAL_COIN => (ORIGINAL, ORIGINAL_SHOP),
        RERUN_COIN => (RERUN, RERUN_SHOP),
        _ => return Ok(false),
    };
    let balance = balance(state, id, shop).saturating_add(reward.count);
    write_currency(state, id, shop, balance)?;
    Ok(true)
}

pub(super) fn sync_currency(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let shop = if id == ORIGINAL {
        ORIGINAL_SHOP
    } else {
        RERUN_SHOP
    };
    let balance = balance(state, id, shop);
    write_currency(state, id, shop, balance)
}

fn balance(state: &mut PlayerState, id: &str, shop: &str) -> i64 {
    state
        .get_i64(&["tshop", shop, "coin"])
        .or_else(|| state.get_i64(&["activity", TYPE, id, "coin"]))
        .unwrap_or_default()
        .max(0)
}

fn write_currency(
    state: &mut PlayerState,
    id: &str,
    shop: &str,
    balance: i64,
) -> Result<(), RuleError> {
    if !state.contains(&["tshop", shop]) {
        state.set_value(&["tshop", shop], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&["tshop", shop, "coin"], balance)?;
    state.set_i64(&["activity", TYPE, id, "coin"], balance)?;
    Ok(())
}

pub(crate) fn convert_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    crate::grant::replicate_furniture(state, package, RERUN, reward)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    regular: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act27side_") else {
        return;
    };
    let is_coin = |reward: &RewardBundle| matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN);
    first.retain(|reward| !is_coin(reward));
    regular.retain(|reward| !is_coin(reward));
    let coin = match edition(package, started, false) {
        Some(ORIGINAL) => ORIGINAL_COIN,
        Some(RERUN) => RERUN_COIN,
        _ => return,
    };
    if rank != COMPLETE_STATE {
        return;
    }
    // 关卡表只登记档位，数量按两期 PRTS 货单。剧情、教学和突袭无活动币。
    let main = matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08"
    );
    if main {
        regular.push(RewardBundle::new(coin, stage.ap_cost, "ACTIVITY_ITEM"));
    }
    let count = match suffix {
        "01" | "02" | "03" | "ex01" | "ex02" => 40,
        "04" | "05" => 50,
        "06" | "07" | "08" | "sp01" | "ex03" | "ex04" | "ex05" | "ex06" => 60,
        "sp02" | "ex07" | "ex08" | "s01" | "s02" => 80,
        "sp03" | "s03" | "s04" | "s05" | "mo01" => 100,
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    stage: &str,
    kills: i64,
) -> Result<(), RuleError> {
    if stage != "act27side_mo01" || kills <= 0 {
        return Ok(());
    }
    let Some(limit) = content::detail(package, id)
        .and_then(|row| row.table("ConstData"))
        .and_then(|row| row.i64("CampaignEnemyCnt"))
        .filter(|limit| kills <= *limit)
    else {
        return Ok(());
    };
    let path = ["activity", TYPE, id, "campaignCnt"];
    if kills > state.get_i64(&path).unwrap_or_default().min(limit) {
        state.set_i64(&path, kills)?;
    }
    Ok(())
}
