//! 玛莉娅·临光的两期活动，共用关卡进度，各自保存新闻与证券。

use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::battle::{StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::RuleError;

pub(crate) const ORIGINAL: &str = "act13d5";
pub(crate) const RERUN: &str = "act7sre";
pub(crate) const MEDAL_TEMPLATE: &str = "ActivityCasimirReadNews";
const TYPE: &str = "TYPE_ACT9D0";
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

fn dictionary<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record.list(field).into_iter().flat_map(|entries| {
        (0..entries.len()).filter_map(move |index| {
            let entry = entries.table(index)?;
            Some((entry.str("Key")?, entry.table("Value")?))
        })
    })
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let root = package.root_record(TABLE, "clz_Torappu_ActivityTable")?;
    dictionary(root.table("Activity")?, "TypeAct9d0Data")
        .find_map(|(key, entry)| (key == id).then_some(entry))
}

fn news_config(detail: Record<'_>) -> BTreeMap<&str, &str> {
    dictionary(detail, "NewsServerInfoList")
        .chain(dictionary(detail, "NewsInfoList"))
        .map(|(id, row)| (id, row.str("PreposedStage").unwrap_or_default()))
        .collect()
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
    news: &BTreeMap<&str, &str>,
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

    let path = ["activity", TYPE, id, "news"];
    let mut saved = state
        .get(&path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for (&news_id, &stage) in news {
        if stage.is_empty() || passed(state, stage) {
            saved.entry(news_id).or_insert(json!(0));
        }
    }
    state.set_value(&path, Value::Object(saved))?;
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(id) = edition_at(package, now, true) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    if let Some(detail) = detail(package, id) {
        refresh_state(state, package, now, id, detail, &news_config(detail))?;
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
                refresh_state(state, package, now, id, detail, &news_config(detail))?;
            }
        }
    }
    Ok(())
}

pub fn read_news(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    ids: &[String],
) -> Result<(), RuleError> {
    if edition_at(package, now, true) != Some(id) || !unlocked(state) {
        return Err(RuleError::bad_request("玛莉娅·临光尚未开放"));
    }
    let detail = detail(package, id).ok_or_else(|| RuleError::internal("活动新闻配置缺失"))?;
    let news = news_config(detail);
    if news.is_empty() {
        return Err(RuleError::internal("活动新闻配置缺失"));
    }
    if ids.is_empty() || ids.len() > news.len() {
        return Err(RuleError::bad_request("新闻列表无效"));
    }
    for id in ids {
        let Some(&stage) = news.get(id.as_str()) else {
            return Err(RuleError::bad_request("未知新闻"));
        };
        if !stage.is_empty() && !passed(state, stage) {
            return Err(RuleError::bad_request("新闻尚未解锁"));
        }
    }
    refresh_state(state, package, now, id, detail, &news)?;
    let path = ["activity", TYPE, id, "news"];
    let mut saved = state
        .get(&path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for id in ids {
        if saved.get(id).and_then(Value::as_i64).unwrap_or(0) <= 0 {
            saved.insert(id.clone(), json!(now));
        }
    }
    state.set_value(&path, Value::Object(saved))?;
    crate::medal_progress::settle_casimir_progress_medals(state, package, now)
}

pub(crate) fn read_count(state: &mut PlayerState, package: &Package, id: &str) -> Option<i64> {
    let news = news_config(detail(package, id)?);
    let Value::Object(saved) = state.get(&["activity", TYPE, id, "news"])? else {
        return None;
    };
    Some(
        news.keys()
            .filter(|&&id| saved.get(id).and_then(Value::as_i64).unwrap_or(0) > 0)
            .count() as i64,
    )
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
    let permanent_start = package
        .record("retro_table", "RetroActList", RETRO)?
        .i64("StartTime")?;
    Some(now >= permanent_start)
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

    let (first_count, regular) = match code {
        "01" | "02" => (40, stage.ap_cost),
        "03" | "04" => (60, stage.ap_cost),
        "05" | "06" => (80, stage.ap_cost),
        "07" | "08" => (100, stage.ap_cost),
        "ex01" | "ex02" | "ex03" => (60, 0),
        "ex04" | "ex05" | "ex06" => (80, 0),
        "ex07" | "ex08" => (100, 0),
        _ => return,
    };
    if victory == COMPLETE_STATE {
        first.push(RewardBundle::new(token, first_count, "ACTIVITY_ITEM"));
    }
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
