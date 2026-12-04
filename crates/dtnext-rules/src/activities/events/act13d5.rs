//! 玛莉娅·临光的两期活动，共用关卡进度，各自保存新闻与证券。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::json;

use crate::activities::shared::tables::dictionary;
use crate::act9d0::{detail, refresh_news, TYPE};
use crate::battle::{StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::RuleError;

pub(crate) const ORIGINAL: &str = "act13d5";
pub(crate) const RERUN: &str = "act7sre";
pub(crate) const MEDAL_TEMPLATE: &str = "ActivityCasimirReadNews";
const TABLE: &str = "activity_table";
const TOKEN: &str = "act13d5_token_securities";
const RERUN_TOKEN: &str = "act13d5_token_securities_rep_1";
const MAIN_ENTRY: &str = "main_01-10";
const RETRO: &str = "permanent_sidestory_6_Maria_Nearl";

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

// 1.1.90 的勋章参数后来被复刻内容覆盖，勋章 ID 沿用同一套。
pub(crate) fn original_medal_params(id: &str, params: &mut [String]) {
    match (id, params) {
        ("medal_activity_13d5_02", [activity, _, target]) => {
            *activity = ORIGINAL.into();
            *target = "100".into();
        }
        ("medal_activity_13d5_07", [missions, _]) => {
            *missions = (1..=25)
                .map(|n| format!("13D5Activity_{n}"))
                .collect::<Vec<_>>()
                .join(";");
        }
        ("medal_activity_13d5_08", [activity, _]) => *activity = ORIGINAL.into(),
        ("medal_activity_13d5_09", [_, deadline]) => *deadline = "1604519999".into(),
        ("medal_activity_13d5_10", [activity, token, target]) => {
            *activity = ORIGINAL.into();
            *token = TOKEN.into();
            *target = "4000".into();
        }
        _ => {}
    }
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [ORIGINAL, RERUN].into_iter().find(|id| {
        let Some(basic) = package.record(TABLE, "BasicInfo", id) else {
            return false;
        };
        let end_field = if reward_period {
            "RewardEndTime"
        } else {
            "EndTime"
        };
        let (Some(start), Some(end)) = (basic.i64("StartTime"), basic.i64(end_field)) else {
            return false;
        };
        start > 0 && (start..=end).contains(&now)
    })
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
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
    if !state.contains(&campaign) {
        state.set_i64(&campaign, 0)?;
    }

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
        crate::mission::refresh_act13d5_missions(state, package, now)?;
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
    let stage = package.record("stage_table", "Stages", stage)?;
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
        && package.record("retro_table", "StageList", stage).is_some()
        && package.record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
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
                || crate::retro::flag(state, &["retro", "block", RETRO, "open"])))
}

fn is_securities(id: &str) -> bool {
    matches!(id, TOKEN | RERUN_TOKEN)
}

pub(crate) fn grant_securities(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (id, shop) = match reward.id.as_str() {
        TOKEN => (ORIGINAL, "shop_act13d5"),
        RERUN_TOKEN => (RERUN, "shop_act7sre"),
        _ => return Ok(false),
    };
    let path = ["tshop", shop, "coin"];
    let mirror = ["activity", TYPE, id, "coin"];
    let old = state
        .get_i64(&path)
        .or_else(|| state.get_i64(&mirror))
        .unwrap_or(0);
    let new = old.saturating_add(reward.count);
    state.set_i64(&path, new)?;
    state.set_i64(&mirror, new)?;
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
    first.retain(|reward| !is_securities(&reward.id));
    normal.retain(|reward| !is_securities(&reward.id));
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
