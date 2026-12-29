//! 回收站按已完成房间的业务时间累计。线格式见 2.7.91 PlayerBuildingRecycle。

use crate::timeline::ActivationFlag;
use dtnext_rules_core::tables::BUILDING_TABLE as TABLE;
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::skills::ActiveBuff;
use dtnext_rules_core::prelude::*;
use crate::mood;
use crate::room::speed::round4 as round_speed;
use std::collections::{BTreeMap, HashMap};

const MOOD_COST_PROJECTION: &[&str] = &["building", "recycleMoodCostProjectionAt"];

activation_switch!(MOOD_COST_PROJECTION, mood_cost_projection_enabled, enable_mood_cost_projection);

const ROOM: &str = "RECYCLE";
const ACTIVE: &[&str] = &["building", "recycleEnabledAt"];
pub const COMPLETION_FIX: ActivationFlag = ActivationFlag(&["building", "recycleCompletionFixedAt"]);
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

activation_switch!(ACTIVE, enabled, enable);

fn room_path<'a>(slot: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", ROOM, slot, field]
}

fn config(package: &Package) -> Option<Record<'_>> {
    package.root(TABLE)?.table("RecycleRoomConsts")
}

fn phase(state: &mut PlayerState, package: &Package, slot: &str) -> RuleResult<Option<Phase>> {
    let base = ["building", "roomSlots", slot];
    if state
        .get_str(&[base[0], base[1], base[2], "roomId"])
        .as_deref()
        != Some(ROOM)
        || state.get_i64(&[base[0], base[1], base[2], "state"]) != Some(2)
    {
        return Ok(None);
    }
    let level = state.get_i64(&[base[0], base[1], base[2], "level"])
        .or_internal("回收站缺少等级")?;
    Ok(Some(phase_data(package, level).or_internal("回收站等级参数缺失或无效")?))
}

fn phase_data(package: &Package, level: i64) -> Option<Phase> {
    let root = package.root(TABLE)?;
    let data = root.table("RecycleData")?;
    let info = crate::construction::phase_at(data, level)?;
    let constants = root.table("RecycleRoomConsts")?;
    let work = constants.i64("RecycleTimeRequirement").filter(|n| *n > 0)?;
    let capacity = constants
        .i64("RecycleBaseCapacity")?
        .saturating_add(info.i64("RecycleCapacity")?);
    Some(Phase {
        capacity: usize::try_from(capacity)
            .ok()
            .filter(|n| (1..=128).contains(n))?,
        work: work as f64,
        base_speed: round_speed(f64::from(
            info.f32("RecycleSpeed").filter(|value| *value > 0.0)?,
        )),
        staff_speed: round_speed(f64::from(data.f32("BasicSpeedBuff")?)),
        boost_speed: round_speed(f64::from(constants.f32("RecycleBoostSpeed")?)),
        boost_unlocked: level >= constants.i64("RecycleSpeedUpUnlockLevel")?,
    })
}

pub(crate) fn working(state: &mut PlayerState, package: &Package, slot: &str, now: i64) -> RuleResult<bool> {
    Ok(ext_get_i64(state, ACTIVE).is_some_and(|enabled_at| enabled_at <= now)
        && phase(state, package, slot)?.is_some_and(|phase| {
            state
                .array_len(&room_path(slot, "productList"))
                .unwrap_or(0)
                < phase.capacity
        })
        && pool(package, now)?.is_some())
}

fn slots(state: &mut PlayerState) -> Vec<String> {
    state.object_keys(&["building", "rooms", ROOM]).unwrap_or_default()
}

struct Pool {
    id: String,
    extra: String,
    requirement: i64,
    start: i64,
    end: i64,
}

fn pool(package: &Package, now: i64) -> RuleResult<Option<Pool>> {
    Ok(pool_window(package, now)?.0)
}

fn pool_window(package: &Package, now: i64) -> RuleResult<(Option<Pool>, Option<i64>)> {
    let mut selected: Option<Pool> = None;
    let mut next_start = None;
    let pools = package.record_entries(TABLE, POOLS).or_internal("回收站缺少奖池配置")?;
    for (id, record) in pools {
        let record = record.or_internal("回收站奖池记录无效")?;
        let start = record.require_i64("ItemPoolStartTime")?;
        let end = record.require_i64("ItemPoolEndTime")?;
        if start > now {
            next_start = Some(next_start.map_or(start, |next: i64| next.min(start)));
            continue;
        }
        if end < now
            || selected.as_ref().is_some_and(|pool| (start, id) < (pool.start, pool.id.as_str()))
        {
            continue;
        }
        selected = Some(Pool {
            id: id.to_owned(),
            extra: record.require_str("ExtraPoolId")?.to_owned(),
            requirement: record.require_i64("ExtraPoolRequirement")?,
            start,
            end,
        });
    }
    let next_end = selected.as_ref().and_then(|pool| pool.end.checked_add(1));
    Ok((selected, next_start.into_iter().chain(next_end).min()))
}

/// 账号轮询只刷新已启用回收站的奖池，不推进产出或消耗加速时间。
pub fn refresh_pool_ids(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<BTreeMap<String, String>> {
    let mut active = BTreeMap::new();
    if ext_get_i64(state, ACTIVE).is_none_or(|enabled_at| now < enabled_at) {
        return Ok(active);
    }
    let rooms = slots(state);
    if rooms.is_empty() {
        return Ok(active);
    }
    let current = pool(package, now)?.map(|pool| pool.id).unwrap_or_default();
    for slot in rooms {
        if phase(state, package, &slot)?.is_some() {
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
) -> RuleResult<Value> {
    let serial_path = ["building", "recycle", slot, "serial"];
    let points_path = ["building", "recycle", slot, pool.id.as_str(), "extraPoints"];
    let serial = ext_get_i64(state, &serial_path)
        .unwrap_or(0)
        .saturating_add(1);
    let points = ext_get_i64(state, &points_path).unwrap_or(0).max(0);
    let extra = pool.requirement > 0 && points >= pool.requirement && !pool.extra.is_empty();
    let pool_id = if extra { &pool.extra } else { &pool.id };
    let entries = package.record(TABLE, ITEMS, pool_id)
        .and_then(|pool| pool.list("Items"))
        .or_internal("回收站缺少奖池产物")?;
    let mut rewards = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        let item = entries.table(i).or_internal("回收站产物记录无效")?;
        let weight = item.i64("Weight").filter(|n| *n > 0).or_internal("回收站产物权重无效")?;
        let id = item.require_str("ItemId")?;
        let count = item.i64("Count").filter(|n| *n > 0).or_internal("回收站产物数量无效")?;
        let ty = crate::item::item_type_name(package, id).or_internal("回收站产物类型无效")?;
        let reward = (id, count, ty, item.require_i64("ExtraPoolValueChange")?);
        rewards.push((reward, weight as u64));
    }
    let weight: u64 = rewards.iter().map(|entry| entry.1).sum();
    RuleError::internal_if(weight == 0, "回收站奖池为空")?;
    // 只依赖持久化的抽取序号和玩家/房间标识，切分区间不改变下一件产物。
    let uid = state.uid().unwrap_or_default();
    let seed = crate::random::fnv1a_from(
        serial as u64, &[uid.as_bytes(), slot.as_bytes(), pool_id.as_bytes()],
    );
    let ticket = crate::random::splitmix64(seed) % weight;
    let (id, count, ty, change) = crate::random::weighted_at(ticket, rewards)
        .or_internal("回收站奖池权重与产物不符")?;
    ext_set_i64(state, &serial_path, serial)?;
    let remaining = if extra { points.saturating_sub(pool.requirement) } else { points };
    ext_set_i64(state, &points_path, remaining.saturating_add(change).max(0))?;
    Ok(json!({"id": id, "count": count, "type": ty}))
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

fn write_boost(state: &mut PlayerState, slot: &str, remaining: f64) -> RuleResult {
    ext_set(
        state,
        &["building", "recycle", slot, "exactBoost"],
        Value::from(remaining),
    )?;
    state.set_i64(&room_path(slot, "boostRemainTime"), remaining.ceil() as i64)?;
    Ok(())
}

fn same_completion_time(a: f64, b: f64, fixed: bool) -> bool {
    // 累加的浮点尾差不应让整秒产出推迟一秒。
    fixed && (a - b).abs() <= 1e-6
}

/// 先消费区间旧速度，只在完成一份产物时抽取；满仓不消耗剩余提效时间。
pub(crate) fn advance(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let enabled_at = some_or!(ext_get_i64(state, ACTIVE), return Ok(()));
    let fixed = COMPLETION_FIX.enabled(state);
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
        let phase = some_or!(phase(state, package, &slot)?, continue);
        let mut products = stock(state, &slot);
        let before = products.len();
        if before >= phase.capacity {
            continue;
        }
        let mut progress = state
            .get_f64(&room_path(&slot, "curPoint"))
            .unwrap_or(0.0)
            .clamp(0.0, phase.work);
        let mut boost = boost_remaining(state, &slot);
        let bonus = state
            .get_f64(&["building", "rooms", ROOM, &slot, "buff", "speed"])
            .unwrap_or(0.0);
        // 导入档和首次直接领取可能跨过多个奖池。空档只移动时间基线，不消耗提效。
        let mut start = last;
        while start < now && products.len() < phase.capacity {
            let (active, boundary) = pool_window(package, start)?;
            let until = boundary.unwrap_or(now).min(now);
            // 新口径在区间内计算小数秒，避免把它反复加到较大的 Unix 时间戳。
            let (mut cursor, end) = if fixed {
                (0.0, until.saturating_sub(start) as f64)
            } else {
                (start as f64, until as f64)
            };
            start = until;
            let Some(pool) = active else { continue };
            while cursor < end && products.len() < phase.capacity {
                let boosted = boost > 0.0;
                let rate = speed(phase, bonus, boosted).max(0.01);
                let remaining = (phase.work - progress).max(0.0) / rate;
                let span = (end - cursor).min(if boosted { boost } else { f64::INFINITY });
                let consumed = if remaining > span && !same_completion_time(remaining, span, fixed) {
                    progress += span * rate;
                    span
                } else {
                    products.push(draw(state, package, &slot, &pool)?);
                    progress = 0.0;
                    remaining.min(span)
                };
                cursor += consumed;
                if boosted {
                    boost = (boost - consumed).max(0.0);
                }
            }
        }
        if products.len() != before {
            crate::medal::record_recycle(state, (products.len() - before) as i64)?;
            state.set_value(&room_path(&slot, "productList"), Value::Array(products))?;
        }
        state.set_f64(&room_path(&slot, "curPoint"), progress.min(phase.work))?;
        write_boost(state, &slot, boost)?;
    }
    Ok(())
}

pub(crate) fn next_boundary(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Option<i64>> {
    let Some(enabled_at) = ext_get_i64(state, ACTIVE) else { return Ok(None) };
    if enabled_at > now {
        return Ok(Some(enabled_at));
    }
    let slots = slots(state);
    if slots.is_empty() {
        return Ok(None);
    }
    let mut next = None;
    let mut include = |at: i64| {
        if at > now {
            next = Some(next.map_or(at, |prev: i64| prev.min(at)));
        }
    };
    if let Some(boundary) = pool_window(package, now)?.1 {
        include(boundary);
    }
    for slot in slots {
        if let Some(at) = state.get_i64(&room_path(&slot, "completeWorkTime")) {
            include(at);
        }
        if let Some(time) = state.get_i64(&room_path(&slot, "boostRemainTime")) {
            if time > 0 && working(state, package, &slot, now)? {
                include(now.saturating_add(time));
            }
        }
    }
    Ok(next)
}

pub(crate) fn project(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> RuleResult {
    let enabled_at = some_or!(ext_get_i64(state, ACTIVE), return Ok(()));
    if now < enabled_at {
        return Ok(());
    }
    let fixed = COMPLETION_FIX.enabled(state);
    let rooms = slots(state);
    if rooms.is_empty() {
        return Ok(());
    }
    let pool = pool(package, now)?;
    for slot in rooms {
        let phase = some_or!(phase(state, package, &slot)?, continue);
        let products = stock(state, &slot);
        let running = products.len() < phase.capacity && pool.is_some();
        let boost = boost_remaining(state, &slot);
        let progress = state
            .get_f64(&room_path(&slot, "curPoint"))
            .unwrap_or(0.0)
            .clamp(0.0, phase.work);
        let mut bonus = 0.0;
        for inst in crate::room::room_members(state, &slot) {
            if state.get_f64(&["building", "chars", &inst.to_string(), "ap"]).unwrap_or(1.0) <= 0.0 {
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

fn prepare(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
    grant: impl FnOnce(&mut PlayerState, &[RewardBundle]) -> RuleResult<Vec<RewardBundle>>,
) -> RuleResult<Vec<RewardBundle>> {
    let mut candidate = state.fork();
    prepare(&mut candidate, package, now)?;
    let mut rewards = Vec::new();
    for slot in slots(&mut candidate) {
        if !requested.contains(&slot) || phase(&mut candidate, package, &slot)?.is_none() {
            continue;
        }
        let products = stock(&mut candidate, &slot);
        if products.is_empty() {
            continue;
        }
        let bundles = products
            .iter()
            .map(|product| {
                let id = product["id"].as_str()?;
                let count = product["count"].as_i64().filter(|count| *count > 0)?;
                let ty = crate::item::item_type_name(package, id)?;
                Some(RewardBundle::new(id, count, ty))
            })
            .collect::<Option<Vec<_>>>()
            .or_internal("回收站库存产物缺失或无效")?;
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
) -> RuleResult<bool> {
    let phase = some_or!(phase(state, package, slot)?.filter(|phase| phase.boost_unlocked), return Ok(false));
    if phase.boost_speed <= 0.0 || costs.is_empty() || costs.len() > 128 {
        return Ok(false);
    }
    let config = some_or!(config(package), return Ok(false));
    let limit = config.require_i64("RecycleBoostLimit")?;
    let protect = config.require_i64("RecycleBoostLimitProtect")?.max(limit);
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
        .any(|(id, count)| state.get_i64_or_zero(&["inventory", id]) < *count)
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
