pub mod campaign;
pub mod open_server;

use crate::prelude::*;
use crate::tables::SHOP_CLIENT_TABLE;
use crate::{
    ext::{ext_get_i64, ext_set_i64},
    reset::game_day_key,
};
use open_server::{lookup, OPEN_SERVER_TABLE};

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
const OPEN_GRANTED_AT: &[&str] = &["backflow", "openGrantedAt"];
const RESOURCE_OPEN_REFRESH_AT: &[&str] = &["backflow", "resourceOpenRefreshAt"];

pub fn table(pkg: &Package) -> Option<Record<'_>> {
    pkg.root(OPEN_SERVER_TABLE)?
        .table("PlayerReturn")
}

pub fn value_i64(value: &Value) -> i64 {
    value.i64_or_zero()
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

fn imported_current(state: &mut PlayerState) -> Option<Value> {
    if !state.get(OPEN).is_some_and(|open| is_true(&open)) {
        return None;
    }
    let current = state.get(CURRENT)?;
    let start = current["start"].as_i64()?;
    (start > 0 && value_i64(&current["finishTs"]) > start).then_some(current)
}

// 导入档的 remain 是旧存档最后一次在线当天的余额，不能从导入日重新起算。
fn open_anchor(state: &mut PlayerState, current: &Value, now: i64) -> (i64, Option<i64>) {
    let start = value_i64(&current["start"]);
    let granted = ext_get_i64(state, OPEN_GRANTED_AT);
    if ext_get_i64(state, OWNED) == Some(start) || granted == Some(start) {
        return (ext_get_i64(state, OPEN_DAY).unwrap_or_else(|| game_day_key(now)), granted);
    }
    let observed = state.get_i64(&["status", "lastOnlineTs"])
        .filter(|&ts| start <= ts && ts <= now).unwrap_or(start);
    (game_day_key(observed), Some(start))
}

fn needs_mission_status_upgrade(state: &mut PlayerState) -> bool {
    ext_get_i64(state, MISSION_STATUS_ENCODING)
        .is_none_or(|version| version < NATIVE_MISSION_STATUS_ENCODING)
        && owned_current(state).is_some()
}

pub fn upgrade_mission_status_encoding(state: &mut PlayerState) -> RuleResult {
    if !needs_mission_status_upgrade(state) {
        return Ok(());
    }
    let mut current = some_or!(owned_current(state), return Ok(()));
    for bucket in ["daily", "long"] {
        let groups = some_or!(current["mission"][bucket].as_object_mut(), continue);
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
    ext_set_i64(
        state,
        MISSION_STATUS_ENCODING,
        NATIVE_MISSION_STATUS_ENCODING,
    )?;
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
    let groups = some_or!(cfg.list("MissionGroupId"), return Default::default());
    (0..groups.len())
        .filter_map(|i| {
            let id = groups.str(i)?;
            let group = lookup(data, "MissionDataMap", id)?;
            if group.enum_value("Type")? != i64::from(!daily) { return None; }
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

fn record_period(state: &mut PlayerState, start: i64, granted_at: i64, day: i64, login_day: i64) -> RuleResult {
    ext_set_i64(state, OWNED, start)?;
    ext_set_i64(state, MISSION_STATUS_ENCODING, NATIVE_MISSION_STATUS_ENCODING)?;
    ext_set_i64(state, LOGIN_DAY, login_day)?;
    ext_set_i64(state, OPEN_DAY, day)?;
    ext_set_i64(state, OPEN_GRANTED_AT, granted_at)?;
    Ok(())
}

pub fn start_period(state: &mut PlayerState, pkg: &Package, now: i64, start: i64) -> RuleResult {
    let day = game_day_key(now);
    record_period(state, start, now, day, day - 1)?;
    refresh(state, pkg, now)
}

// 官服快照已有原生任务状态、首日签到和寻访进度，接续同一期时只补服务端时钟。
pub fn resume_period(state: &mut PlayerState, pkg: &Package, captured_at: i64) -> RuleResult {
    let Some(current) = imported_current(state) else { return Ok(()) };
    let start = value_i64(&current["start"]);
    if start > captured_at || table(pkg).and_then(|data| group(data, current["groupId"].as_str()?)).is_none() {
        return Ok(());
    }
    let observed = [state.get_i64_or_zero(&["status", "lastOnlineTs"]), crate::mission::last_refresh_ts(state)]
        .into_iter().filter(|&ts| ts <= captured_at).max().unwrap_or(start).max(start);
    let day = game_day_key(observed);
    record_period(state, start, start, day, day)
}

fn refresh_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    current: &mut Value,
) -> RuleResult {
    let day = game_day_key(now);
    let (previous, granted_at) = open_anchor(state, current, now);
    if previous > day {
        return Ok(());
    }
    let resource_periods = if value_i64(&current["fullOpen"]["remain"]) > 0 {
        open_server::force_open_periods(pkg, None)
    } else {
        Vec::new()
    };
    for field in ["fullOpen", "campaignFullOpen"] {
        let Some(slot) = current.get_mut(field).filter(|slot| slot.is_object()) else { continue };
        let periods = (field == "fullOpen").then_some(resource_periods.as_slice());
        let (remaining, today) =
            open_remaining(pkg, now, previous, granted_at, periods, value_i64(&slot["remain"]));
        slot["remain"] = json!(remaining);
        slot["today"] = json!(today);
        if let Some(periods) = periods {
            // 全服全开也会在游戏日内切换；只在这里查表，状态同步用存档提示判断。
            let next = if remaining > 0 {
                periods
                    .iter()
                    .flat_map(|&(start, end)| [start, end.saturating_add(1)])
                    .filter(|&ts| ts > now)
                    .min()
                    .unwrap_or(0)
            } else {
                0
            };
            ext_set_i64(state, RESOURCE_OPEN_REFRESH_AT, next)?;
        }
    }
    if let Some(granted) = granted_at {
        ext_set_i64(state, OPEN_GRANTED_AT, granted)?;
    }
    ext_set_i64(state, OPEN_DAY, day)?;
    Ok(())
}

fn open_remaining(
    pkg: &Package,
    now: i64,
    previous: i64,
    granted_at: Option<i64>,
    public_resource: Option<&[(i64, i64)]>,
    remaining: i64,
) -> (i64, bool) {
    let remaining = remaining.clamp(0, 90);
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
    let remaining = open_server::remaining_open_days(remaining, previous, day, granted_at, paused);
    (remaining, remaining > 0 && !paused(now))
}

pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    upgrade_mission_status_encoding(state)?;
    let owned = owned_current(state);
    let managed = owned.is_some();
    let mut current = some_or!(owned.or_else(|| imported_current(state)), return Ok(()));
    if now < value_i64(&current["start"]) {
        return Ok(());
    }
    refresh_open(state, pkg, now, &mut current)?;
    let day = game_day_key(now);
    let old = ext_get_i64(state, LOGIN_DAY).unwrap_or(day);
    if managed && day > old {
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
                .or_internal("回归签到天数上限缺失")?;
            pack["loginRecord"] = json!((value_i64(&pack["loginRecord"]) + 1).min(cap));
        }
        ext_set_i64(state, LOGIN_DAY, day)?;
    }
    if value_i64(&current["finishTs"]) > 0 && finish(&current, now) {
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
    let last = hidden.max(state.get_i64_or_zero(&["status", "lastOnlineTs"]));
    needs_mission_status_upgrade(state)
        || (last > 0 && now >= last && now - hidden >= 3600)
        || owned_current(state).or_else(|| imported_current(state)).is_some_and(|cur| {
            let start = value_i64(&cur["start"]);
            let anchor = if ext_get_i64(state, OWNED) == Some(start) { LOGIN_DAY } else { OPEN_DAY };
            now >= start
                && (ext_get_i64(state, anchor) != Some(game_day_key(now))
                    || value_i64(&cur["fullOpen"]["remain"]) > 0
                        && ext_get_i64(state, RESOURCE_OPEN_REFRESH_AT)
                            .is_none_or(|ts| ts > 0 && now >= ts))
        })
}

pub fn projects_campaign(state: &mut PlayerState) -> bool {
    state.contains(&["campaignsV2"]) && (owned_current(state).is_some() || imported_current(state).is_some())
}

pub fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: Progress,
    amount: i64,
) -> RuleResult {
    if amount <= 0 || state.get(OPEN).is_none_or(|open| !is_true(&open)) {
        return Ok(());
    }
    let current = some_or!(owned_current(state), return Ok(()));
    if finish(&current, now) || now < value_i64(&current["start"]) {
        return Ok(());
    }
    refresh(state, pkg, now)?;
    let mut current = some_or!(owned_current(state), return Ok(()));
    let data = some_or!(table(pkg), return Ok(()));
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
            let defs = some_or!(
                lookup(data, "MissionDataMap", id).and_then(|row| row.list("MissionList")),
                continue
            );
            let rows = some_or!(rows.as_array_mut(), continue);
            for row in rows {
                if row["status"].as_i64() != Some(MISSION_ONGOING) {
                    continue;
                }
                let Some(spec) = defs
                    .records()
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
    open_status(state, pkg, now, "fullOpen")
}

pub fn campaign_open(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    open_status(state, pkg, now, "campaignFullOpen")
}

fn open_status(state: &mut PlayerState, pkg: &Package, now: i64, field: &str) -> bool {
    let Some(current) = owned_current(state).or_else(|| imported_current(state)) else { return false };
    let remaining = value_i64(&current[field]["remain"]);
    if remaining <= 0 || now < value_i64(&current["start"]) {
        return false;
    }
    let (previous, granted_at) = open_anchor(state, &current, now);
    if previous > game_day_key(now) {
        return false;
    }
    let periods = (field == "fullOpen").then(|| open_server::force_open_periods(pkg, None));
    open_remaining(pkg, now, previous, granted_at, periods.as_deref(), remaining).1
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
