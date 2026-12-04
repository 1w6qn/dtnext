//! 常驻回归：资格、游戏日、任务、权益和领取均由服务端状态决定。
use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get_i64, ext_set_i64},
    grant::{RewardBundle, grant_rewards_with_chars, merge_items},
    open_server::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE, v3::lookup},
    reset::{game_day_key, latest_game_day_start, next_daily_boundary},
};

const DAY: i64 = 86_400;
const UPGRADE: i64 = 1_773_115_200; // 2026-03-10 12:00 CST
pub use crate::grant::GrantOutcome;

const CURRENT: &[&str] = &["backflow", "currentV2"];
// Native V2 mission status, separate from the generic mission state enum.
const MISSION_ONGOING: i64 = 0;
const MISSION_CLAIMABLE: i64 = 1;
const MISSION_CLAIMED: i64 = 2;

const MISSION_STATUS_ENCODING: &[&str] = &["backflow", "missionStatusEncoding"];
const NATIVE_MISSION_STATUS_ENCODING: i64 = 1;

const OPEN: &[&str] = &["backflow", "open"];
const OWNED: &[&str] = &["backflow", "managedStart"];
const LOGIN_DAY: &[&str] = &["backflow", "loginDay"];
const SEEN: &[&str] = &["backflow", "lastSeen"];
const OPEN_DAY: &[&str] = &["backflow", "openDay"];

fn table(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?
        .table("PlayerReturn")
}

fn value_i64(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn is_true(value: &Value) -> bool {
    value.as_bool() == Some(true) || value.as_i64() == Some(1)
}

fn group<'a>(data: Record<'a>, id: &str) -> Option<Record<'a>> {
    lookup(data, "GroupDataMap", id)
}

fn select_group(data: Record<'_>, offline: i64) -> Option<Record<'_>> {
    let tier = if offline >= 180 * DAY {
        180
    } else if offline >= 60 * DAY {
        60
    } else {
        30
    };
    let prefix = format!("{tier}_g_");
    let groups = data.list("GroupDataMap")?;
    (0..groups.len())
        .filter_map(|index| groups.table(index)?.table("Value"))
        .filter_map(|entry| {
            let id = entry.str("GroupId")?;
            let tail = id
                .strip_prefix("returnGroup_")
                .or_else(|| id.strip_prefix("return_"))?;
            let edition: u32 = tail.strip_prefix(&prefix)?.parse().ok()?;
            Some((edition, id, entry))
        })
        .max_by_key(|(edition, id, _)| (*edition, *id))
        .map(|(_, _, entry)| entry)
}

fn guide_done(state: &mut PlayerState, pkg: &Package) -> bool {
    if state
        .get_i64(&["dungeon", "stages", "main_01-10", "state"])
        .unwrap_or(0)
        < 2
        || state.get_i64(&["status", "level"]).unwrap_or(0) < 8
    {
        return false;
    }
    if state.get_i64(&["mission", "missionGroups", "guide_g_8"]) == Some(1) {
        return true;
    }
    let Some(missions) = pkg
        .root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)
        .and_then(|root| root.table("OpenServerV3Data"))
        .and_then(|data| data.list("MissionData"))
    else {
        return false;
    };
    let mut mandatory = (0..missions.len())
        .filter_map(|i| missions.table(i)?.table("Value"))
        .filter(|mission| mission.i64("OpenServerMissionType") == Some(0))
        .filter_map(|mission| mission.str("Id"))
        .peekable();
    mandatory.peek().is_some()
        && mandatory.all(|id| {
            state.get_i64(&["mission", "missions", "GUIDE_V3", id, "state"])
                == Some(crate::mission::MISSION_STATE_CLAIMED)
        })
}

fn owned_current(state: &mut PlayerState) -> Option<Value> {
    let start = ext_get_i64(state, OWNED)?;
    let current = state.get(CURRENT)?;
    (current["start"].as_i64() == Some(start)).then_some(current)
}

pub(crate) fn owns_period(state: &mut PlayerState) -> bool {
    owned_current(state).is_some()
}

fn needs_mission_status_upgrade(state: &mut PlayerState) -> bool {
    ext_get_i64(state, MISSION_STATUS_ENCODING)
        .is_none_or(|version| version < NATIVE_MISSION_STATUS_ENCODING)
        && owned_current(state).is_some()
}

fn upgrade_mission_status_encoding(state: &mut PlayerState) -> Result<(), RuleError> {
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

fn finish(current: &Value, now: i64) -> bool {
    now >= value_i64(&current["finishTs"])
}

fn daily_slots(data: Record<'_>, cfg: Record<'_>) -> usize {
    cfg.str("CheckinGroupId")
        .and_then(|id| lookup(data, "CheckinDataMap", id))
        .and_then(|group| group.list("CheckinItemList"))
        .map_or(0, |rows| rows.len())
}

fn list_tables(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |i| list.table(i))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Progress {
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

fn build_missions(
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
            let rows: Vec<_> = list_tables(group.list("MissionList")?)
                .filter_map(|mission| {
                    let (_, target) = mission_spec(id, mission)?;
                    Some(json!({"missionId":mission.str("MissionId")?, "current":0, "target":target, "status":MISSION_ONGOING}))
                })
                .collect();
            Some((id.to_string(), Value::Array(rows)))
        })
        .collect()
}

fn initialize(
    state: &mut PlayerState,
    pkg: &Package,
    data: Record<'_>,
    cfg: Record<'_>,
    now: i64,
    last: i64,
) -> Result<(), RuleError> {
    let id = cfg
        .str("GroupId")
        .ok_or_else(|| RuleError::internal("回归组缺少 ID"))?;
    let duration = cfg
        .i64("TaskDays")
        .filter(|d| (1..=90).contains(d))
        .ok_or_else(|| RuleError::internal("回归任务期限无效"))?;
    let start = latest_game_day_start(now);
    let end = start + duration * DAY;
    let resource_days = cfg.i64("AllOpenDays").unwrap_or(0).clamp(0, 90);
    let campaign_days = cfg.i64("CampAllOpenDays").unwrap_or(0).clamp(0, 90);
    let price_slots = cfg
        .str("PriceGroupId")
        .and_then(|id| lookup(data, "PriceDataMap", id))
        .and_then(|entry| entry.list("Content"))
        .map_or(0, |slots| slots.len());
    let login_pack = cfg.str("CheckinGpId").filter(|id| !id.is_empty())
        .and_then(|id| lookup(data, "CheckinGpData", id).map(|row| (id,row)))
        .map(|(id,row)| json!({
            "hasBought":false, "groupId":id, "loginRecord":0, "recvStage":0,
            "checkinFinTs":start + row.i64("GetTime").unwrap_or(0).clamp(0,90) * DAY,
            "gpSaleEndAt":start + 14 * DAY
        }))
        .unwrap_or_else(|| json!({"hasBought":false,"groupId":"","loginRecord":0,"recvStage":0,"checkinFinTs":0,"gpSaleEndAt":0}));
    let pool = cfg
        .str("GachaPoolId")
        .filter(|id| !id.is_empty())
        .unwrap_or("");
    let pool_end = if pool.is_empty() { 0 } else { end };
    let mut packs = serde_json::Map::new();
    if let Some(list) = cfg.list("GiftPackageIdList") {
        for i in 0..list.len() {
            if let Some(id) = list.str(i).filter(|id| !id.is_empty()) {
                packs.insert(id.into(), json!({"boughtCount":0, "saleEndAt":end}));
            }
        }
    }
    state.set_value(
        &["backflow"],
        json!({
            "open":true, "version":1, "currentV2":{
                "start":start, "finishTs":end, "lastOnlineTs":last, "groupId":id, "reward":false,
                "checkIn":{"groupId":cfg.str("CheckinGroupId").unwrap_or(""),"history":[]},
                "fullOpen":{"last":resource_days,"remain":resource_days,"today":false},
                "campaignFullOpen":{"remain":campaign_days,"today":false},
                "gacha":{"poolId":pool,"endTs":pool_end},
                "mission":{"point":0,"stageAwardSt":vec![1;price_slots],"dailySupplySt":[],
                    "long":build_missions(data,cfg,false),"daily":build_missions(data,cfg,true)},
                "backGiftPack":{"packs":packs},"cumulativeLoginPack":login_pack
            }
        }),
    )?;
    if !pool.is_empty() {
        crate::gacha::reset_return_pity(state, pool, now)?;
    }
    ext_set_i64(state, OWNED, start)?;
    ext_set_i64(state, MISSION_STATUS_ENCODING, NATIVE_MISSION_STATUS_ENCODING)?;
    ext_set_i64(state, LOGIN_DAY, game_day_key(now) - 1)?;
    ext_set_i64(state, OPEN_DAY, game_day_key(now))?;
    refresh(state, pkg, now, true)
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
    for field in ["fullOpen", "campaignFullOpen"] {
        let slot = &mut current[field];
        let (remaining, today) =
            open_remaining(pkg, now, previous, field, value_i64(&slot["remain"]));
        slot["remain"] = json!(remaining);
        slot["today"] = json!(today);
    }
    ext_set_i64(state, OPEN_DAY, day)?;
    Ok(())
}

fn open_remaining(
    pkg: &Package,
    now: i64,
    previous: i64,
    field: &str,
    remaining: i64,
) -> (i64, bool) {
    let mut remaining = remaining.clamp(0, 90);
    if remaining == 0 {
        return (0, false);
    }
    let day = game_day_key(now);
    let public_resource =
        (field == "fullOpen").then(|| crate::open_server::v3::force_open_periods(pkg, None));
    let paused = |ts| {
        if let Some(periods) = &public_resource {
            crate::open_server::v3::force_open_at(periods, ts)
        } else {
            crate::campaign::training_publicly_open(pkg, ts)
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

fn refresh(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    online: bool,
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
    if online && day > old {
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
            now >= value_i64(&cur["start"]) && ext_get_i64(state, LOGIN_DAY) != Some(game_day_key(now))
        })
}

pub fn projects_campaign(state: &mut PlayerState) -> bool {
    owned_current(state).is_some() && state.contains(&["campaignsV2"])
}

pub fn refresh_online(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    login: bool,
) -> Result<(), RuleError> {
    upgrade_mission_status_encoding(state)?;
    let hidden = ext_get_i64(state, SEEN).unwrap_or(0);
    let last = hidden.max(state.get_i64(&["status", "lastOnlineTs"]).unwrap_or(0));
    if now < last {
        return Ok(());
    }
    let current = owned_current(state);
    let imported = current.is_none()
        && state.get(OPEN).is_some_and(|open| is_true(&open))
        && state
            .get_i64(&["backflow", "currentV2", "finishTs"])
            .is_none_or(|end| now < end);
    if login
        && !imported
        && current.as_ref().is_none_or(|entry| finish(entry, now))
        && last > 0
        && now >= UPGRADE
        && now - last >= 30 * DAY
        && guide_done(state, pkg)
    {
        if let Some((data, cfg)) =
            table(pkg).and_then(|data| select_group(data, now - last).map(|cfg| (data, cfg)))
        {
            initialize(state, pkg, data, cfg, now, last)?;
        }
    } else if current.is_some() {
        refresh(state, pkg, now, true)?;
    }
    if login || (last > 0 && now - hidden >= 3600) {
        ext_set_i64(state, SEEN, now)?;
    }
    Ok(())
}

pub(crate) fn advance(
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
    refresh(state, pkg, now, false)?;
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
        // 跨日后的首个实际业务请求亦算在线；不会因为客户端没先主动 sync 而漏记。
        refresh(state, pkg, now, true)?;
        let Some(refreshed) = owned_current(state) else {
            return Ok(());
        };
        current = refreshed;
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
                let Some(spec) = list_tables(defs)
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

pub(crate) fn resource_open(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    open_status(state, pkg, now, "fullOpen").unwrap_or(false)
}

pub(crate) fn campaign_open(state: &mut PlayerState, pkg: &Package, now: i64) -> Option<bool> {
    open_status(state, pkg, now, "campaignFullOpen")
}

fn open_status(state: &mut PlayerState, pkg: &Package, now: i64, field: &str) -> Option<bool> {
    let current = owned_current(state)?;
    if now < value_i64(&current["start"]) {
        return Some(false);
    }
    let day = game_day_key(now);
    let previous = ext_get_i64(state, OPEN_DAY).unwrap_or(day);
    Some(
        previous <= day
            && open_remaining(
                pkg,
                now,
                previous,
                field,
                value_i64(&current[field]["remain"]),
            )
            .1,
    )
}

pub(crate) fn gacha_available(state: &mut PlayerState, pool: &str, now: i64) -> bool {
    state.get(CURRENT).is_some_and(|cur| {
        cur["gacha"]["poolId"].as_str() == Some(pool)
            && now >= value_i64(&cur["start"])
            && now < value_i64(&cur["gacha"]["endTs"])
    }) && state.get(OPEN).is_some_and(|open| is_true(&open))
}

pub fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: &str,
    id: Option<&str>,
    index: Option<i64>,
) -> Result<GrantOutcome, RuleError> {
    if !matches!(kind, "once" | "checkIn" | "mission" | "milestone" | "loginPack") {
        return Ok(GrantOutcome::default());
    }
    claim_inner(state, pkg, now, kind, id, index)
}

#[derive(Debug)]
pub enum NativeRewardClaim {
    Welcome,
    SignIn(i64),
    MissionGroup(String),
    AllMissions,
    Points,
}

pub fn claim_native(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    action: &NativeRewardClaim,
) -> Result<GrantOutcome, RuleError> {
    let (kind, id, index) = match action {
        NativeRewardClaim::Welcome => ("once", None, None),
        NativeRewardClaim::SignIn(index) => ("checkIn", None, Some(*index)),
        NativeRewardClaim::MissionGroup(id) => ("missionGroup", Some(id.as_str()), None),
        NativeRewardClaim::AllMissions => ("allMissions", None, None),
        NativeRewardClaim::Points => ("allMilestones", None, None),
    };
    claim_inner(state, pkg, now, kind, id, index)
}

fn claim_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: &str,
    id: Option<&str>,
    index: Option<i64>,
) -> Result<GrantOutcome, RuleError> {
    let Some(data) = table(pkg) else {
        return Ok(GrantOutcome::default());
    };
    upgrade_mission_status_encoding(state)?;
    let mut draft = state.fork();
    refresh(&mut draft, pkg, now, false)?;
    let Some(mut cur) = owned_current(&mut draft) else {
        return Ok(GrantOutcome::default());
    };
    if now < value_i64(&cur["start"]) || (finish(&cur, now) && kind != "loginPack") {
        return Ok(GrantOutcome::default());
    }
    let Some(cfg) = cur["groupId"].as_str().and_then(|id| group(data, id)) else {
        return Ok(GrantOutcome::default());
    };
    let index = index.and_then(|i| usize::try_from(i).ok());
    let mut selected = Vec::new();
    match kind {
        "once" if !is_true(&cur["reward"]) => {
            let Some(items) = cfg
                .str("OnceGroupId")
                .and_then(|id| lookup(data, "OnceDataMap", id))
                .and_then(|row| row.list("RewardList"))
            else {
                return Err(RuleError::internal("缺少回归欢迎奖励"));
            };
            selected.extend(RewardBundle::from_list(pkg, items));
            cur["reward"] = json!(true);
        }
        "checkIn" => {
            let Some(index) = index else {
                return Ok(GrantOutcome::default());
            };
            let Some(slot) = cur["checkIn"]["history"]
                .get_mut(index)
                .filter(|slot| value_i64(slot) == 1)
            else {
                return Ok(GrantOutcome::default());
            };
            let Some(items) = cfg
                .str("CheckinGroupId")
                .and_then(|id| lookup(data, "CheckinDataMap", id))
                .and_then(|row| row.list("CheckinItemList"))
                .and_then(|rows| {
                    list_tables(rows).find(|item| item.i64("Order") == Some(index as i64 + 1))
                })
                .and_then(|row| row.list("RewardList"))
            else {
                return Err(RuleError::internal("缺少回归签到奖励"));
            };
            selected.extend(RewardBundle::from_list(pkg, items));
            *slot = json!(0);
        }
        "mission" | "missionGroup" | "allMissions" => {
            for bucket in ["daily", "long"] {
                if bucket == "daily" && ext_get_i64(&mut draft, LOGIN_DAY) != Some(game_day_key(now)) {
                    continue;
                }
                let Some(groups) = cur["mission"][bucket].as_object_mut() else {
                    continue;
                };
                for (group, rows) in groups {
                    if kind == "missionGroup" && id != Some(group.as_str()) {
                        continue;
                    }
                    let Some(rows) = rows.as_array_mut() else { continue; };
                    for slot in rows.iter_mut().filter(|row| row["status"].as_i64() == Some(MISSION_CLAIMABLE)) {
                        let Some(mission_id) = slot["missionId"].as_str() else { continue; };
                        if kind == "mission" && id != Some(mission_id) {
                            continue;
                        }
                        let items = lookup(data, "MissionDataMap", group)
                            .and_then(|row| row.list("MissionList"))
                            .and_then(|rows| list_tables(rows).find(|row|
                                row.str("MissionId") == Some(mission_id)))
                            .and_then(|row| row.list("RewardList"))
                            .ok_or_else(|| RuleError::internal("缺少回归任务奖励"))?;
                        selected.extend(RewardBundle::from_list(pkg, items));
                        slot["status"] = json!(MISSION_CLAIMED);
                        if kind == "mission" { break; }
                    }
                }
            }
        }
        "milestone" | "allMilestones" => {
            let points = value_i64(&cur["mission"]["point"]);
            let Some(slots) = cur["mission"]["stageAwardSt"].as_array_mut() else {
                return Ok(GrantOutcome::default());
            };
            for (slot_index, slot) in slots.iter_mut().enumerate() {
                if value_i64(slot) != 1 || (kind == "milestone" && index != Some(slot_index)) {
                    continue;
                }
                let row = cfg
                    .str("PriceGroupId")
                    .and_then(|id| lookup(data, "PriceDataMap", id))
                    .and_then(|row| row.list("Content"))
                    .and_then(|rows| list_tables(rows).find(|row|
                        row.i64("SortId") == Some(slot_index as i64 + 1)))
                    .ok_or_else(|| RuleError::internal("缺少回归馈赠配置"))?;
                if row.i64("PointRequire").is_none_or(|need| points < need) {
                    continue;
                }
                let items = row.list("RewardList")
                    .ok_or_else(|| RuleError::internal("缺少回归馈赠奖励"))?;
                selected.extend(RewardBundle::from_list(pkg, items));
                *slot = json!(0);
            }
        }
        "loginPack" => {
            let pack = &mut cur["cumulativeLoginPack"];
            if !is_true(&pack["hasBought"]) || now >= value_i64(&pack["checkinFinTs"]) {
                return Ok(GrantOutcome::default());
            }
            let Some(rows) = pack["groupId"]
                .as_str()
                .and_then(|id| lookup(data, "CheckinGpData", id))
            else {
                return Err(RuleError::internal("缺少回归累计登录礼包配置"));
            };
            let cap = rows.i64("TotalCheckInDay").unwrap_or(0);
            let received = value_i64(&pack["recvStage"]).clamp(0, cap.max(0));
            let target = value_i64(&pack["loginRecord"]).clamp(0, cap.max(0));
            let defs = rows
                .list("RewardDict")
                .ok_or_else(|| RuleError::internal("缺少回归累计登录奖励"))?;
            for day in (received + 1)..=target {
                let key = day.to_string();
                let items = (0..defs.len())
                    .filter_map(|i| defs.table(i))
                    .find(|entry| {
                        entry.str("Key") == Some(key.as_str()) || entry.i64("Key") == Some(day)
                    })
                    .and_then(|entry| entry.list("Value"))
                    .ok_or_else(|| RuleError::internal("缺少回归累计登录档位"))?;
                selected.extend(RewardBundle::from_list(pkg, items));
            }
            pack["recvStage"] = json!(target);
        }
        _ => {}
    }
    if selected.is_empty() {
        return Ok(GrantOutcome::default());
    }
    let mut outcome = GrantOutcome::default();
    for item in selected {
        if matches!(
            item.id.as_str(),
            "return_credit_token" | "return_credit_token2"
        ) && item.count > 0
        {
            cur["mission"]["point"] =
                json!(value_i64(&cur["mission"]["point"]).saturating_add(item.count));
            outcome.reward_items.push(
                json!({"id":item.id,"type":item.item_type,"count":item.count,"charGet":null}),
            );
            continue;
        }
        if crate::item::is_consumable_type(&item.item_type) {
            let expiries = (item.item_type == "AP_SUPPLY").then(|| {
                json!({
                    (&item.id): value_i64(&cur["finishTs"]).max(next_daily_boundary(now))
                })
            });
            let items = crate::grant::grant_activity_rewards(
                &mut draft,
                pkg,
                now,
                "backflow",
                std::slice::from_ref(&item),
                expiries.as_ref(),
            )?;
            outcome.reward_items.extend(items.iter().map(|reward|
                json!({"id":reward.id,"type":reward.ty,"count":reward.count,"charGet":null})
            ));
            merge_items(&mut outcome.items, items);
            continue;
        }
        let result = grant_rewards_with_chars(&mut draft, pkg, now, &[item])?;
        if result.reward_items.is_empty() {
            return Err(RuleError::internal("回归奖励无法入账"));
        }
        outcome.reward_items.extend(result.reward_items);
        merge_items(&mut outcome.items, result.items);
    }
    draft.set_value(CURRENT, cur)?;
    *state = draft;
    Ok(outcome)
}

#[derive(Clone, Copy)]
pub(crate) enum PackOffer {
    Once { end: i64, bought: i64 },
    Progress { end: i64 },
}

pub(crate) fn pack_offer(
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
    let product = pkg.record("shop_client_table", "ShopGPDataDict", good_id)?;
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

pub(crate) fn mark_pack_purchased(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<Option<GrantOutcome>, RuleError> {
    let Some(offer) = pack_offer(state, pkg, now, id) else {
        return Ok(None);
    };
    match offer {
        PackOffer::Once { bought, .. } => {
            let mut current = owned_current(state).expect("active offer implies current period");
            current["backGiftPack"]["packs"][id]["boughtCount"] = json!(bought.saturating_add(1));
            state.set_value(CURRENT, current)?;
            Ok(Some(GrantOutcome::default()))
        }
        PackOffer::Progress { .. } => {
            refresh(state, pkg, now, true)?;
            let mut current = owned_current(state).expect("active offer implies current period");
            current["cumulativeLoginPack"]["hasBought"] = json!(true);
            state.set_value(CURRENT, current)?;
            claim(state, pkg, now, "loginPack", None, None).map(Some)
        }
    }
}

pub(crate) fn today_end(now: i64) -> i64 {
    next_daily_boundary(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_status_upgrade_is_once_and_skips_imported_periods() {
        let save = r#"{
            "backflow": {"currentV2": {"start": 10, "mission": {
                "daily": {"group": [{"status": 1, "current": 5}]},
                "long": {"group": [{"status": 2}, {"status": 3}]},
                "stageAwardSt": [1, 0], "point": 7
            }}}
        }"#;
        let mut state = PlayerState::from_save_str(save).unwrap();
        let before = state.get(CURRENT).unwrap();
        upgrade_mission_status_encoding(&mut state).unwrap();
        assert_eq!(state.get(CURRENT), Some(before));

        ext_set_i64(&mut state, OWNED, 10).unwrap();
        assert!(needs_status_refresh(&mut state, 10));
        upgrade_mission_status_encoding(&mut state).unwrap();
        let current = state.get(CURRENT).unwrap();
        assert_eq!(current["mission"]["daily"]["group"][0]["status"], json!(0));
        assert_eq!(current["mission"]["daily"]["group"][0]["current"], json!(5));
        assert_eq!(current["mission"]["long"]["group"][0]["status"], json!(1));
        assert_eq!(current["mission"]["long"]["group"][1]["status"], json!(2));
        assert_eq!(current["mission"]["stageAwardSt"], json!([1, 0]));
        assert_eq!(current["mission"]["point"], json!(7));
        upgrade_mission_status_encoding(&mut state).unwrap();
        assert_eq!(state.get(CURRENT), Some(current));
    }

    #[test]
    #[ignore = "requires DTNEXT_BACKFLOW_TEST_PACKAGE pointing to the CN 2.7.91 content package"]
    fn native_claim_all_grants_completed_missions_once() {
        let pkg = Package::open(std::env::var_os("DTNEXT_BACKFLOW_TEST_PACKAGE").unwrap())
            .expect("open the CN 2.7.91 test package");
        let now = 1_794_715_200;
        let data = table(&pkg).unwrap();
        let cfg = group(data, "returnGroup_60_g_4").unwrap();
        let mut state = PlayerState::from_save_str(r#"{"status":{"gold":100}}"#).unwrap();
        initialize(&mut state, &pkg, data, cfg, now, now - 70 * DAY).unwrap();
        let daily = ["backflow", "currentV2", "mission", "daily", "return_60_g_1"];
        let long = ["backflow", "currentV2", "mission", "long", "return_60_g_2"];

        advance(&mut state, &pkg, now, Progress::Ap, 99).unwrap();
        assert_eq!(state.get(&daily).unwrap()[0]["status"], json!(0));
        let empty = claim_native(&mut state, &pkg, now, &NativeRewardClaim::AllMissions).unwrap();
        assert!(empty.reward_items.is_empty());

        advance(&mut state, &pkg, now, Progress::Ap, 1).unwrap();
        advance(&mut state, &pkg, now, Progress::Annihilation, 100).unwrap();
        assert_eq!(state.get(&daily).unwrap()[0]["status"], json!(1));
        assert_eq!(state.get(&long).unwrap()[0]["status"], json!(1));

        let result = claim_native(&mut state, &pkg, now, &NativeRewardClaim::AllMissions).unwrap();
        assert_eq!(result.reward_items.len(), 4);
        assert_eq!(state.get_i64(&["status", "gold"]), Some(17_600));
        assert_eq!(state.get_i64(&["backflow", "currentV2", "mission", "point"]), Some(2));
        assert_eq!(state.get(&daily).unwrap()[0]["status"], json!(2));
        assert_eq!(state.get(&long).unwrap()[0]["status"], json!(2));
        assert_eq!(state.get(&long).unwrap()[1]["status"], json!(0));

        let repeat = claim_native(&mut state, &pkg, now, &NativeRewardClaim::AllMissions).unwrap();
        assert!(repeat.reward_items.is_empty());
        assert_eq!(state.get_i64(&["status", "gold"]), Some(17_600));
        assert_eq!(state.get_i64(&["backflow", "currentV2", "mission", "point"]), Some(2));
    }
}
