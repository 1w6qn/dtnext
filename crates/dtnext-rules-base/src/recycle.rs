//! 回收站按已完成房间的业务时间累计。线格式见 2.7.91 PlayerBuildingRecycle。

use dtnext_rules_core::tables::{BUILDING_TABLE as TABLE, BUILDING_ROOT_CLASS as BEAN};
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::building_skills::ActiveBuff;
use dtnext_rules_core::reward::{GrantedItem, RewardBundle};
use crate::mood;
use crate::RuleError;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const MOOD_COST_PROJECTION: &[&str] = &["building", "recycleMoodCostProjectionAt"];

pub fn mood_cost_projection_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, MOOD_COST_PROJECTION).is_some()
}

pub fn enable_mood_cost_projection(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !mood_cost_projection_enabled(state) {
        ext_set_i64(state, MOOD_COST_PROJECTION, now)?;
    }
    Ok(())
}

const ROOM: &str = "RECYCLE";
const ACTIVE: &[&str] = &["building", "recycleEnabledAt"];
const COMPLETION_FIX: &[&str] = &["building", "recycleCompletionFixedAt"];
const POOLS: &str = "RecycleRoomOutputPoolDatas";
const ITEMS: &str = "RecycleRoomOutputPoolContentDatas";

#[derive(Clone, Copy)]
struct Phase {
    capacity: usize,
    work: f64,
    base_speed: f64,
    staff_speed: f64,
    boost_speed: f64,
    boost_unlocked: bool,
}

pub fn enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ACTIVE).is_some()
}

pub fn enable(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !enabled(state) {
        ext_set_i64(state, ACTIVE, now)?;
    }
    Ok(())
}

pub fn completion_fix_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, COMPLETION_FIX).is_some()
}

pub fn enable_completion_fix(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, COMPLETION_FIX, now)?;
    Ok(())
}

fn room_path<'a>(slot: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", ROOM, slot, field]
}

fn config(package: &Package) -> Option<Record<'_>> {
    package.root_record(TABLE, BEAN)?.table("RecycleRoomConsts")
}

fn phase(state: &mut PlayerState, package: &Package, slot: &str) -> Option<Phase> {
    let base = ["building", "roomSlots", slot];
    if state
        .get_str(&[base[0], base[1], base[2], "roomId"])
        .as_deref()
        != Some(ROOM)
        || state.get_i64(&[base[0], base[1], base[2], "state"]) != Some(2)
    {
        return None;
    }
    let level = state.get_i64(&[base[0], base[1], base[2], "level"])?;
    let root = package.root_record(TABLE, BEAN)?;
    let data = root.table("RecycleData")?;
    let info = data
        .list("Phases")?
        .table(usize::try_from(level.checked_sub(1)?).ok()?)?;
    let constants = root.table("RecycleRoomConsts")?;
    let work = constants.i64("RecycleTimeRequirement").filter(|n| *n > 0)?;
    let capacity = constants
        .i64("RecycleBaseCapacity")?
        .saturating_add(info.i64("RecycleCapacity").unwrap_or(0));
    Some(Phase {
        capacity: usize::try_from(capacity)
            .ok()
            .filter(|n| (1..=128).contains(n))?,
        work: work as f64,
        base_speed: round_speed(f64::from(
            info.f32("RecycleSpeed").filter(|value| *value > 0.0)?,
        )),
        staff_speed: round_speed(f64::from(data.f32("BasicSpeedBuff").unwrap_or(0.0))),
        boost_speed: round_speed(f64::from(constants.f32("RecycleBoostSpeed").unwrap_or(0.0))),
        boost_unlocked: level >= constants.i64("RecycleSpeedUpUnlockLevel")?,
    })
}

pub(crate) fn working(state: &mut PlayerState, package: &Package, slot: &str, now: i64) -> bool {
    ext_get_i64(state, ACTIVE).is_some_and(|enabled_at| enabled_at <= now)
        && phase(state, package, slot).is_some_and(|phase| {
            state
                .array_len(&room_path(slot, "productList"))
                .unwrap_or(0)
                < phase.capacity
        })
        && pool(package, now).is_some()
}

fn slots(state: &mut PlayerState) -> Vec<String> {
    let mut slots = state
        .object_keys(&["building", "rooms", ROOM])
        .unwrap_or_default();
    slots.sort_unstable();
    slots
}

struct Pool {
    id: String,
    extra: String,
    requirement: i64,
    start: i64,
    end: i64,
}

fn pool(package: &Package, now: i64) -> Option<Pool> {
    package
        .keys(TABLE, POOLS)?
        .into_iter()
        .filter_map(|id| {
            let record = package.record(TABLE, POOLS, &id)?;
            let start = record.i64("ItemPoolStartTime")?;
            let end = record.i64("ItemPoolEndTime")?;
            (start <= now && now <= end).then(|| Pool {
                id,
                extra: record.str("ExtraPoolId").unwrap_or_default().to_owned(),
                requirement: record.i64("ExtraPoolRequirement").unwrap_or(0),
                start,
                end,
            })
        })
        .max_by(|a, b| (a.start, &a.id).cmp(&(b.start, &b.id)))
}

/// 账号轮询只刷新已启用回收站的奖池，不推进产出或消耗加速时间。
pub fn refresh_pool_ids(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<BTreeMap<String, String>, RuleError> {
    let mut active = BTreeMap::new();
    if ext_get_i64(state, ACTIVE).is_none_or(|enabled_at| now < enabled_at) {
        return Ok(active);
    }
    let rooms = slots(state);
    if rooms.is_empty() {
        return Ok(active);
    }
    let current = pool(package, now).map(|pool| pool.id).unwrap_or_default();
    for slot in rooms {
        if phase(state, package, &slot).is_some() {
            state.set_value(&room_path(&slot, "poolId"), json!(current))?;
            if !current.is_empty() {
                active.insert(slot, current.clone());
            }
        }
    }
    Ok(active)
}

fn draw(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    pool: &Pool,
) -> Result<Option<Value>, RuleError> {
    let serial_path = ["building", "recycle", slot, "serial"];
    let points_path = ["building", "recycle", slot, pool.id.as_str(), "extraPoints"];
    let serial = ext_get_i64(state, &serial_path)
        .unwrap_or(0)
        .saturating_add(1);
    let points = ext_get_i64(state, &points_path).unwrap_or(0).max(0);
    let extra = pool.requirement > 0 && points >= pool.requirement && !pool.extra.is_empty();
    let pool_id = if extra { &pool.extra } else { &pool.id };
    let Some(entries) = package
        .record(TABLE, ITEMS, pool_id)
        .and_then(|pool| pool.list("Items"))
    else {
        return Ok(None);
    };
    let entries: Vec<_> = (0..entries.len())
        .filter_map(|i| entries.table(i))
        .filter_map(|item| {
            let weight = item.i64("Weight").filter(|weight| *weight > 0)?;
            let id = item.str("ItemId")?;
            let count = item.i64("Count").filter(|count| *count > 0)?;
            let ty = crate::item::item_type_name(package, id)?;
            Some((
                weight as u64,
                id,
                count,
                ty,
                item.i64("ExtraPoolValueChange").unwrap_or(0),
            ))
        })
        .collect();
    let weight: u64 = entries.iter().map(|entry| entry.0).sum();
    if weight == 0 {
        return Ok(None);
    }
    // 只依赖持久化的抽取序号和玩家/房间标识，切分区间不改变下一件产物。
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    let seed = uid
        .bytes()
        .chain(slot.bytes())
        .chain(pool_id.bytes())
        .fold(serial as u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    let mut ticket = crate::random::splitmix64(seed) % weight;
    for (weight, id, count, ty, change) in entries {
        if ticket >= weight {
            ticket -= weight;
            continue;
        }
        ext_set_i64(state, &serial_path, serial)?;
        let remaining = if extra {
            points.saturating_sub(pool.requirement)
        } else {
            points
        };
        ext_set_i64(state, &points_path, remaining.saturating_add(change).max(0))?;
        return Ok(Some(json!({"id": id, "count": count, "type": ty})));
    }
    Ok(None)
}

fn speed(phase: Phase, bonus: f64, boosted: bool) -> f64 {
    if boosted {
        phase.base_speed + bonus + phase.boost_speed
    } else {
        phase.base_speed + bonus
    }
}

fn stock(state: &mut PlayerState, slot: &str) -> Vec<Value> {
    match state.get(&room_path(slot, "productList")) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn boost_remaining(state: &mut PlayerState, slot: &str) -> f64 {
    ext_get(state, &["building", "recycle", slot, "exactBoost"])
        .and_then(|value| value.as_f64())
        .or_else(|| state.get_f64(&room_path(slot, "boostRemainTime")))
        .unwrap_or(0.0)
        .max(0.0)
}

fn write_boost(state: &mut PlayerState, slot: &str, remaining: f64) -> Result<(), RuleError> {
    ext_set(
        state,
        &["building", "recycle", slot, "exactBoost"],
        Value::from(remaining),
    )?;
    state.set_i64(&room_path(slot, "boostRemainTime"), remaining.ceil() as i64)?;
    Ok(())
}

fn round_speed(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn same_completion_time(a: f64, b: f64, fixed: bool) -> bool {
    // 累加的浮点尾差不应让整秒产出推迟一秒。
    fixed && (a - b).abs() <= 1e-6
}

/// 先消费区间旧速度，只在完成一份产物时抽取；满仓不消耗剩余提效时间。
pub(crate) fn advance(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(enabled_at) = ext_get_i64(state, ACTIVE) else {
        return Ok(());
    };
    let fixed = completion_fix_enabled(state);
    for slot in slots(state) {
        let last = state
            .get_i64(&room_path(&slot, "lastUpdateTime"))
            .unwrap_or(now)
            .max(enabled_at);
        if now <= last {
            continue;
        }
        // 建造中的历史时间不可在竣工后补产，旧房间遗留条目也不计入产出。
        let last_path = room_path(&slot, "lastUpdateTime");
        state.set_i64(&last_path, now)?;
        let Some(phase) = phase(state, package, &slot) else {
            continue;
        };
        let Some(pool) = pool(package, last).or_else(|| pool(package, now)) else {
            continue;
        };
        let mut products = stock(state, &slot);
        let before = products.len();
        let start = last.max(pool.start);
        let end = now.min(pool.end.saturating_add(1));
        // 新口径在区间内计算小数秒，避免把它反复加到较大的 Unix 时间戳。
        let (mut cursor, end) = if fixed {
            (0.0, end.saturating_sub(start) as f64)
        } else {
            (start as f64, end as f64)
        };
        let mut progress = state
            .get_f64(&room_path(&slot, "curPoint"))
            .unwrap_or(0.0)
            .clamp(0.0, phase.work);
        let mut boost = boost_remaining(state, &slot);
        let bonus = state
            .get_f64(&["building", "rooms", ROOM, &slot, "buff", "speed"])
            .unwrap_or(0.0);
        while cursor < end && products.len() < phase.capacity {
            let boosted = boost > 0.0;
            let rate = speed(phase, bonus, boosted).max(0.01);
            let remaining = (phase.work - progress).max(0.0) / rate;
            let span = (end - cursor).min(if boosted { boost } else { f64::INFINITY });
            if remaining > span && !same_completion_time(remaining, span, fixed) {
                progress += span * rate;
                cursor += span;
                if boosted {
                    boost = (boost - span).max(0.0);
                }
                continue;
            }
            let Some(item) = draw(state, package, &slot, &pool)? else {
                break;
            };
            products.push(item);
            progress = 0.0;
            let consumed = remaining.min(span);
            cursor += consumed;
            if boosted {
                boost = (boost - consumed).max(0.0);
            }
        }
        if products.len() != before {
            crate::medal::record_recycle(state, (products.len() - before) as i64);
            state.set_value(&room_path(&slot, "productList"), Value::Array(products))?;
        }
        state.set_f64(&room_path(&slot, "curPoint"), progress.min(phase.work))?;
        write_boost(state, &slot, boost)?;
    }
    Ok(())
}

pub(crate) fn next_boundary(state: &mut PlayerState, package: &Package, now: i64) -> Option<i64> {
    let enabled_at = ext_get_i64(state, ACTIVE)?;
    if enabled_at > now {
        return Some(enabled_at);
    }
    let slots = slots(state);
    if slots.is_empty() {
        return None;
    }
    let mut next = package
        .keys(TABLE, POOLS)?
        .into_iter()
        .filter_map(|id| {
            let record = package.record(TABLE, POOLS, &id)?;
            [
                record.i64("ItemPoolStartTime")?,
                record.i64("ItemPoolEndTime")?.saturating_add(1),
            ]
            .into_iter()
            .filter(|at| *at > now)
            .min()
        })
        .min();
    for slot in slots {
        for at in [
            state.get_i64(&room_path(&slot, "completeWorkTime")),
            state
                .get_i64(&room_path(&slot, "boostRemainTime"))
                .filter(|time| *time > 0)
                .filter(|_| working(state, package, &slot, now))
                .map(|time| now.saturating_add(time)),
        ]
        .into_iter()
        .flatten()
        .filter(|at| *at > now)
        {
            next = Some(next.map_or(at, |prev| prev.min(at)));
        }
    }
    next
}

pub(crate) fn project(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Result<(), RuleError> {
    let Some(enabled_at) = ext_get_i64(state, ACTIVE) else {
        return Ok(());
    };
    if now < enabled_at {
        return Ok(());
    }
    let fixed = completion_fix_enabled(state);
    let pool = pool(package, now);
    for slot in slots(state) {
        let Some(phase) = phase(state, package, &slot) else {
            continue;
        };
        let products = stock(state, &slot);
        let running = products.len() < phase.capacity && pool.is_some();
        let boost = boost_remaining(state, &slot);
        let progress = state
            .get_f64(&room_path(&slot, "curPoint"))
            .unwrap_or(0.0)
            .clamp(0.0, phase.work);
        let members = state.get(&["building", "roomSlots", &slot, "charInstIds"]);
        let mut bonus = 0.0;
        for inst in members
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
        {
            if inst <= 0
                || state
                    .get_f64(&["building", "chars", &inst.to_string(), "ap"])
                    .unwrap_or(1.0)
                    <= 0.0
            {
                continue;
            }
            let skilled = active
                .get(&inst)
                .into_iter()
                .flatten()
                .filter(|buff| buff.buff_id.starts_with("recycle_spd&cost"))
                .flat_map(|buff| mood::parse_percent_values(&buff.description))
                .fold(0.0_f64, f64::max);
            bonus += phase.staff_speed + skilled;
        }
        let boost_bonus = if boost > 0.0 { phase.boost_speed } else { 0.0 };
        let effective = speed(phase, bonus, boost > 0.0);
        let work = (phase.work - progress).max(0.0);
        let boosted_seconds = boost.min(work / effective);
        let remaining = (work - boosted_seconds * effective).max(0.0);
        let duration = boosted_seconds + remaining / speed(phase, bonus, false);
        let nearest = duration.round();
        let seconds = if same_completion_time(duration, nearest, fixed) {
            nearest
        } else {
            duration.ceil()
        } as i64;
        let next = if running {
            now.saturating_add(seconds.max(1))
        } else {
            -1
        };
        let pool_id = pool
            .as_ref()
            .map(|pool| pool.id.as_str())
            .unwrap_or_default();
        for (key, value) in [
            ("capacity", phase.capacity as i64),
            ("state", i64::from(running)),
            ("boostRemainTime", boost.ceil() as i64),
            ("completeWorkTime", next),
        ] {
            state.set_i64(&room_path(&slot, key), value)?;
        }
        if !state.contains(&room_path(&slot, "productList")) {
            state.set_value(&room_path(&slot, "productList"), json!([]))?;
        }
        if state
            .get_i64(&room_path(&slot, "lastUpdateTime"))
            .is_none_or(|last| last < enabled_at)
        {
            state.set_i64(&room_path(&slot, "lastUpdateTime"), now)?;
        }
        state.set_f64(&room_path(&slot, "curPoint"), progress)?;
        state.set_f64(&room_path(&slot, "totalPoint"), phase.work)?;
        state.set_f64(&room_path(&slot, "speed"), round_speed(effective))?;
        state.set_value(&room_path(&slot, "poolId"), json!(pool_id))?;
        state.set_f64(
            &["building", "rooms", ROOM, &slot, "buff", "speed"],
            round_speed(bonus),
        )?;
        state.set_f64(
            &["building", "rooms", ROOM, &slot, "buff", "boostSpeed"],
            round_speed(boost_bonus),
        )?;
        if next > now
            && state
                .get_i64(&["event", "building"])
                .is_none_or(|at| at <= now || at > next)
        {
            state.set_i64(&["event", "building"], next)?;
        }
    }
    Ok(())
}

fn prepare(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let had_clock = crate::accrue::building_clock(state).is_some();
    enable(state, now)?;
    if had_clock {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)
    } else {
        advance(state, package, now)
    }
}

pub fn settle_with(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    requested: &[String],
    grant: impl FnOnce(&mut PlayerState, &[RewardBundle]) -> Result<Vec<GrantedItem>, RuleError>,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut candidate = state.fork();
    prepare(&mut candidate, package, now)?;
    let mut rewards = Vec::new();
    for slot in slots(&mut candidate) {
        if !requested.contains(&slot) || phase(&mut candidate, package, &slot).is_none() {
            continue;
        }
        let products = stock(&mut candidate, &slot);
        if products.is_empty() {
            continue;
        }
        let Some(bundles) = products
            .iter()
            .map(|product| {
                let id = product["id"].as_str()?;
                let count = product["count"].as_i64().filter(|count| *count > 0)?;
                let ty = crate::item::item_type_name(package, id)?;
                Some(RewardBundle::new(id, count, ty))
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        rewards.extend(bundles);
        candidate.set_value(&room_path(&slot, "productList"), json!([]))?;
    }
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    let granted = grant(&mut candidate, &rewards)?;
    crate::accrue::refresh_staffing(&mut candidate, Some(package), now)?;
    *state = candidate;
    Ok(granted)
}

pub fn boost(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot: &str,
    costs: &[RewardBundle],
) -> Result<bool, RuleError> {
    let Some(phase) = phase(state, package, slot).filter(|phase| phase.boost_unlocked) else {
        return Ok(false);
    };
    if phase.boost_speed <= 0.0 || costs.is_empty() || costs.len() > 128 {
        return Ok(false);
    }
    let Some(config) = config(package) else {
        return Ok(false);
    };
    let limit = config.i64("RecycleBoostLimit").unwrap_or(0);
    let protect = config
        .i64("RecycleBoostLimitProtect")
        .unwrap_or(limit)
        .max(limit);
    let mut quantities = BTreeMap::<&str, i64>::new();
    let mut added = 0_i64;
    for cost in costs {
        if cost.count <= 0 || cost.item_type != "MATERIAL" {
            return Ok(false);
        }
        let Some(seconds) = package
            .record(TABLE, "RecycleRoomInputItemDatas", &cost.id)
            .and_then(|item| item.i64("AddedTime"))
            .filter(|seconds| *seconds > 0)
        else {
            return Ok(false);
        };
        let qty = quantities.entry(&cost.id).or_default();
        *qty = qty.saturating_add(cost.count);
        added = added.saturating_add(seconds.saturating_mul(cost.count));
    }
    if quantities
        .iter()
        .any(|(id, count)| state.get_i64(&["inventory", id]).unwrap_or(0) < *count)
    {
        return Ok(false);
    }
    let mut candidate = state.fork();
    prepare(&mut candidate, package, now)?;
    let remain = boost_remaining(&mut candidate, slot);
    let updated = remain + added as f64;
    if remain >= limit as f64 || updated > protect as f64 {
        return Ok(false);
    }
    for (id, count) in quantities {
        crate::item::Resource::Inventory(id).debit(&mut candidate, Some((package, now)), id, count)?;
    }
    write_boost(&mut candidate, slot, updated)?;
    crate::accrue::refresh_staffing(&mut candidate, Some(package), now)?;
    *state = candidate;
    Ok(true)
}
