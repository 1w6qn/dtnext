//! 常驻回归的任务进度、跨日刷新与限时全开权益。

pub mod campaign;
pub mod open_server;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use crate::tables::SHOP_CLIENT_TABLE;
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get_i64, ext_set_i64},
    reset::{game_day_key, latest_game_day_start},
};
use open_server::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE, lookup};

pub const DAY: i64 = 86_400;
pub const CURRENT: &[&str] = &["backflow", "currentV2"];
// 回归 V2 使用独立的任务状态编码，与普通任务不同。
const MISSION_ONGOING: i64 = 0;
pub const MISSION_CLAIMABLE: i64 = 1;
pub const MISSION_CLAIMED: i64 = 2;

const MISSION_STATUS_ENCODING: &[&str] = &["backflow", "missionStatusEncoding"];
const NATIVE_MISSION_STATUS_ENCODING: i64 = 1;

pub const OPEN: &[&str] = &["backflow", "open"];
const OWNED: &[&str] = &["backflow", "managedStart"];
pub const LOGIN_DAY: &[&str] = &["backflow", "loginDay"];
pub const SEEN: &[&str] = &["backflow", "lastSeen"];
const OPEN_DAY: &[&str] = &["backflow", "openDay"];
const RESOURCE_OPEN_REFRESH_AT: &[&str] = &["backflow", "resourceOpenRefreshAt"];

pub fn table(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?
        .table("PlayerReturn")
}

pub fn value_i64(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

pub fn is_true(value: &Value) -> bool {
    value.as_bool() == Some(true) || value.as_i64() == Some(1)
}

pub fn group<'a>(data: Record<'a>, id: &str) -> Option<Record<'a>> {
    lookup(data, "GroupDataMap", id)
}

pub fn owned_current(state: &mut PlayerState) -> Option<Value> {
    let start = ext_get_i64(state, OWNED)?;
    let current = state.get(CURRENT)?;
    (current["start"].as_i64() == Some(start)).then_some(current)
}

pub fn owns_period(state: &mut PlayerState) -> bool {
    owned_current(state).is_some()
}

fn needs_mission_status_upgrade(state: &mut PlayerState) -> bool {
    ext_get_i64(state, MISSION_STATUS_ENCODING)
        .is_none_or(|version| version < NATIVE_MISSION_STATUS_ENCODING)
        && owned_current(state).is_some()
}

pub fn upgrade_mission_status_encoding(state: &mut PlayerState) -> Result<(), RuleError> {
    if !needs_mission_status_upgrade(state) {
        return Ok(());
    }
    let Some(mut current) = owned_current(state) else {
        return Ok(());
    };
    for bucket in ["daily", "long"] {
        let Some(groups) = current["mission"][bucket].as_object_mut() else {
            continue;
        };
        for rows in groups.values_mut().filter_map(Value::as_array_mut) {
            for row in rows {
                let native = match row["status"].as_i64() {
                    Some(1) => MISSION_ONGOING,
                    Some(2) => MISSION_CLAIMABLE,
                    Some(3) => MISSION_CLAIMED,
                    _ => continue,
                };
                row["status"] = json!(native);
            }
        }
    }
    state.set_value(CURRENT, current)?;
    ext_set_i64(state, MISSION_STATUS_ENCODING, NATIVE_MISSION_STATUS_ENCODING)?;
    Ok(())
}

pub fn finish(current: &Value, now: i64) -> bool {
    now >= value_i64(&current["finishTs"])
}

fn daily_slots(data: Record<'_>, cfg: Record<'_>) -> usize {
    cfg.str("CheckinGroupId")
        .and_then(|id| lookup(data, "CheckinDataMap", id))
        .and_then(|group| group.list("CheckinItemList"))
        .map_or(0, |rows| rows.len())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Ap,
    Annihilation,
    Trade,
    Gold,
}

// ReturnMissionItemData 不含数值目标字段；国服内容以任务 ID 区分计数事件，以文案提供阈值。
fn mission_spec(group: &str, row: Record<'_>) -> Option<(Progress, i64)> {
    let category = match group.rsplit('_').next()? {
        "1" => Progress::Ap,
        "2" => Progress::Annihilation,
        "3" => Progress::Trade,
        "4" => Progress::Gold,
        _ => return None,
    };
    let id = row.str("MissionId")?;
    let prefix = if matches!(category, Progress::Ap) {
        "daily"
    } else {
        "perm"
    };
    if !id
        .strip_prefix(group)?
        .strip_prefix('_')?
        .starts_with(prefix)
    {
        return None;
    }
    let desc = row.str("Desc")?;
    let digits = desc.find(|ch: char| ch.is_ascii_digit())?;
    let tail = &desc[digits..];
    let len = tail
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(tail.len());
    let target: i64 = tail[..len].parse().ok()?;
    (target > 0).then_some((category, target))
}

pub fn build_missions(
    data: Record<'_>,
    cfg: Record<'_>,
    daily: bool,
) -> serde_json::Map<String, Value> {
    let Some(groups) = cfg.list("MissionGroupId") else {
        return Default::default();
    };
    (0..groups.len())
        .filter_map(|i| {
            let id = groups.str(i)?;
            let group = lookup(data, "MissionDataMap", id)?;
            if group.i64("Type").unwrap_or(0) != i64::from(!daily) { return None; }
            let rows: Vec<_> = group.list("MissionList")?.records()
                .filter_map(|mission| {
                    let (_, target) = mission_spec(id, mission)?;
                    Some(json!({"missionId":mission.str("MissionId")?, "current":0, "target":target, "status":MISSION_ONGOING}))
                })
                .collect();
            Some((id.to_string(), Value::Array(rows)))
        })
        .collect()
}

/// 新一期回归数据和寻访保底已初始化后，再登记托管期并执行首日刷新。
pub fn start_period(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    start: i64,
) -> Result<(), RuleError> {
    ext_set_i64(state, OWNED, start)?;
    ext_set_i64(state, MISSION_STATUS_ENCODING, NATIVE_MISSION_STATUS_ENCODING)?;
    ext_set_i64(state, LOGIN_DAY, game_day_key(now) - 1)?;
    ext_set_i64(state, OPEN_DAY, game_day_key(now))?;
    refresh(state, pkg, now)
}

fn refresh_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    current: &mut Value,
) -> Result<(), RuleError> {
    let day = game_day_key(now);
    let previous = ext_get_i64(state, OPEN_DAY).unwrap_or(day);
    if previous > day {
        return Ok(());
    }
    let resource_periods = if value_i64(&current["fullOpen"]["remain"]) > 0 {
        open_server::force_open_periods(pkg, None)
    } else {
        Vec::new()
    };
    for field in ["fullOpen", "campaignFullOpen"] {
        let slot = &mut current[field];
        let periods = (field == "fullOpen").then_some(resource_periods.as_slice());
        let (remaining, today) =
            open_remaining(pkg, now, previous, periods, value_i64(&slot["remain"]));
        slot["remain"] = json!(remaining);
        slot["today"] = json!(today);
        if let Some(periods) = periods {
            // 全服全开也会在游戏日内切换；只在这里查表，状态同步用存档提示判断。
            let next = if remaining > 0 {
                periods.iter().flat_map(|&(start, end)| [start, end.saturating_add(1)])
                    .filter(|&ts| ts > now).min().unwrap_or(0)
            } else {
                0
            };
            ext_set_i64(state, RESOURCE_OPEN_REFRESH_AT, next)?;
        }
    }
    ext_set_i64(state, OPEN_DAY, day)?;
    Ok(())
}

fn open_remaining(
    pkg: &Package,
    now: i64,
    previous: i64,
    public_resource: Option<&[(i64, i64)]>,
    remaining: i64,
) -> (i64, bool) {
    let mut remaining = remaining.clamp(0, 90);
    if remaining == 0 {
        return (0, false);
    }
    let day = game_day_key(now);
    let paused = |ts| {
        if let Some(periods) = public_resource {
            open_server::force_open_at(periods, ts)
        } else {
            campaign::training_publicly_open(pkg, ts)
        }
    };
    // 至多扫过内容包支持的最长回归权益及中间公共活动；过长的历史间隔不保留权益。
    if day.saturating_sub(previous) > 366 {
        return (0, false);
    }
    for offset in previous..day {
        if remaining == 0 {
            break;
        }
        let date = latest_game_day_start(now) - (day - offset) * DAY;
        if !paused(date) {
            remaining -= 1;
        }
    }
    (remaining, remaining > 0 && !paused(now))
}

pub fn refresh(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    upgrade_mission_status_encoding(state)?;
    let Some(mut current) = owned_current(state) else {
        return Ok(());
    };
    if now < value_i64(&current["start"]) {
        return Ok(());
    }
    refresh_open(state, pkg, now, &mut current)?;
    let day = game_day_key(now);
    let old = ext_get_i64(state, LOGIN_DAY).unwrap_or(day);
    if day > old {
        if !finish(&current, now) {
            if let Some((data, cfg)) = table(pkg)
                .and_then(|data| group(data, current["groupId"].as_str()?).map(|cfg| (data, cfg)))
            {
                let max = daily_slots(data, cfg);
                if let Some(history) = current["checkIn"]["history"]
                    .as_array_mut()
                    .filter(|history| history.len() < max)
                {
                    history.push(json!(1));
                }
                current["mission"]["daily"] = Value::Object(build_missions(data, cfg, true));
            }
        }
        let pack = &mut current["cumulativeLoginPack"];
        if now < value_i64(&pack["checkinFinTs"]) {
            let cap = table(pkg)
                .and_then(|d| lookup(d, "CheckinGpData", pack["groupId"].as_str()?))
                .and_then(|row| row.i64("TotalCheckInDay"))
                .unwrap_or(0);
            pack["loginRecord"] = json!((value_i64(&pack["loginRecord"]) + 1).min(cap));
        }
        ext_set_i64(state, LOGIN_DAY, day)?;
    }
    if finish(&current, now) {
        let pack = &current["cumulativeLoginPack"];
        let extra = value_i64(&current["fullOpen"]["remain"]) > 0
            || value_i64(&current["campaignFullOpen"]["remain"]) > 0
            || is_true(&pack["hasBought"]) && now < value_i64(&pack["checkinFinTs"]);
        state.set_value(OPEN, json!(extra))?;
    }
    state.set_value(CURRENT, current)?;
    Ok(())
}

pub fn needs_status_refresh(state: &mut PlayerState, now: i64) -> bool {
    let hidden = ext_get_i64(state, SEEN).unwrap_or(0);
    let last = hidden.max(state.get_i64(&["status", "lastOnlineTs"]).unwrap_or(0));
    needs_mission_status_upgrade(state)
        || (last > 0 && now >= last && now - hidden >= 3600)
        || owned_current(state).is_some_and(|cur| {
            now >= value_i64(&cur["start"])
                && (ext_get_i64(state, LOGIN_DAY) != Some(game_day_key(now))
                    || value_i64(&cur["fullOpen"]["remain"]) > 0
                        && ext_get_i64(state, RESOURCE_OPEN_REFRESH_AT)
                            .is_none_or(|ts| ts > 0 && now >= ts))
        })
}

pub fn projects_campaign(state: &mut PlayerState) -> bool {
    owned_current(state).is_some() && state.contains(&["campaignsV2"])
}

pub fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: Progress,
    amount: i64,
) -> Result<(), RuleError> {
    if amount <= 0 || state.get(OPEN).is_none_or(|open| !is_true(&open)) {
        return Ok(());
    }
    let Some(current) = owned_current(state) else {
        return Ok(());
    };
    if finish(&current, now) || now < value_i64(&current["start"]) {
        return Ok(());
    }
    refresh(state, pkg, now)?;
    let Some(mut current) = owned_current(state) else {
        return Ok(());
    };
    let Some(data) = table(pkg) else {
        return Ok(());
    };
    let bucket = if matches!(kind, Progress::Ap) {
        "daily"
    } else {
        "long"
    };
    if bucket == "daily" && ext_get_i64(state, LOGIN_DAY) != Some(game_day_key(now)) {
        return Ok(());
    }
    if let Some(groups) = current["mission"][bucket].as_object_mut() {
        for (id, rows) in groups {
            let Some(defs) =
                lookup(data, "MissionDataMap", id).and_then(|row| row.list("MissionList"))
            else {
                continue;
            };
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            for row in rows {
                if row["status"].as_i64() != Some(MISSION_ONGOING) {
                    continue;
                }
                let Some(spec) = defs.records()
                    .find(|def| def.str("MissionId") == row["missionId"].as_str())
                    .and_then(|def| mission_spec(id, def))
                else {
                    continue;
                };
                if kind != spec.0 {
                    continue;
                }
                let target = value_i64(&row["target"]);
                let progress = value_i64(&row["current"])
                    .saturating_add(amount)
                    .min(target);
                row["current"] = json!(progress);
                if progress >= target {
                    row["status"] = json!(MISSION_CLAIMABLE);
                }
            }
        }
    }
    state.set_value(CURRENT, current)?;
    Ok(())
}

pub fn resource_open(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    open_status(state, pkg, now, "fullOpen").unwrap_or(false)
}

pub fn campaign_open(state: &mut PlayerState, pkg: &Package, now: i64) -> Option<bool> {
    open_status(state, pkg, now, "campaignFullOpen")
}

fn open_status(state: &mut PlayerState, pkg: &Package, now: i64, field: &str) -> Option<bool> {
    let current = owned_current(state)?;
    if now < value_i64(&current["start"]) {
        return Some(false);
    }
    let day = game_day_key(now);
    let previous = ext_get_i64(state, OPEN_DAY).unwrap_or(day);
    let remaining = value_i64(&current[field]["remain"]);
    if remaining <= 0 || previous > day {
        return Some(false);
    }
    let periods = (field == "fullOpen")
        .then(|| open_server::force_open_periods(pkg, None));
    Some(open_remaining(pkg, now, previous, periods.as_deref(), remaining).1)
}

pub fn gacha_available(state: &mut PlayerState, pool: &str, now: i64) -> bool {
    state.get(CURRENT).is_some_and(|cur| {
        cur["gacha"]["poolId"].as_str() == Some(pool)
            && now >= value_i64(&cur["start"])
            && now < value_i64(&cur["gacha"]["endTs"])
    }) && state.get(OPEN).is_some_and(|open| is_true(&open))
}

#[derive(Clone, Copy)]
pub enum PackOffer {
    Once { end: i64, bought: i64 },
    Progress { end: i64 },
}

pub fn pack_offer(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    good_id: &str,
) -> Option<PackOffer> {
    let cur = owned_current(state)?;
    if now < value_i64(&cur["start"]) {
        return None;
    }
    let data = table(pkg)?;
    let product = pkg.record(SHOP_CLIENT_TABLE, "ShopGPDataDict", good_id)?;
    match product.i64("CondTrigPackageType")? {
        1 => {
            let pack = &cur["cumulativeLoginPack"];
            let definition = lookup(data, "CheckinGpData", pack["groupId"].as_str()?)?;
            let end = value_i64(&pack["gpSaleEndAt"]);
            (definition.str("BindGpgoodId") == Some(good_id)
                && now < end
                && now < value_i64(&pack["checkinFinTs"])
                && !is_true(&pack["hasBought"]))
            .then_some(PackOffer::Progress { end })
        }
        2 => {
            let pack = cur["backGiftPack"]["packs"].get(good_id)?;
            let end = pack["saleEndAt"].as_i64()?;
            (now < end).then_some(PackOffer::Once {
                end,
                bought: value_i64(&pack["boughtCount"]),
            })
        }
        _ => None,
    }
}
