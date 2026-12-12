//! 回溯的内容补缺、周领取机会和成功签到后的结晶领取。
//!
//! 原生 `supplement=true` 表示本周已经补充（没有领取机会），不是“可以领取”。
//! 周锚属于服务端状态，放在 dnExt.retro；旧 lst/nst 只无损归档，不解释其含义。
//! 主线活动常驻章节由活动规则投影，其余回溯块使用事相结晶解锁。

use dtnext_data::Package;
use dtnext_state::{ObjectStamp, PartitionStamp, PlayerState};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Weak};

use crate::retro::{RETRO_ROOT_CLASS, RETRO_TABLE};
use crate::RuleError;

const ACT_LIST: &str = "RetroActList";
const TRAIL_LIST: &str = "RetroTrailList";
const RETRO_TYPE: &str = "enum__Torappu_RetroType";
const MAX_COIN: i64 = i32::MAX as i64;

/// 一次内容/周边界刷新。刷新只恢复领取机会，不直接发结晶。
#[derive(Debug, Clone, Default)]
pub struct RetroRefresh {
    pub changed: bool,
    /// 此前没有 coin 字段，本次按 InitRetroCoin 初始化。
    pub seeded: bool,
    pub added_blocks: usize,
    pub added_trails: usize,
    pub weekly_reset: bool,
}

/// 必须在“实际成功签到”的同一准备态调用；重复签到不能调用本入口。
#[derive(Debug, Clone, Default)]
pub struct RetroClaim {
    pub changed: bool,
    pub refresh: RetroRefresh,
    pub granted: i64,
    pub coin: i64,
    pub cap: i64,
}

struct Constants {
    initial: i64,
    per_week: i64,
    caps: Vec<(i64, i64)>,
}

impl Constants {
    fn load(pkg: &Package) -> Result<Self, RuleError> {
        let root = pkg
            .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
            .ok_or_else(|| RuleError::internal("回溯内容缺少根记录"))?;
        let initial = content_count(root.i64("InitRetroCoin"), "InitRetroCoin")?;
        let per_week = content_count(root.i64("RetroCoinPerWeek"), "RetroCoinPerWeek")?;
        let levels = root
            .list("RetroCoinMaxOfLevels")
            .ok_or_else(|| RuleError::internal("回溯内容缺少等级上限"))?;
        let mut caps = Vec::with_capacity(levels.len());
        for index in 0..levels.len() {
            let level = levels
                .table(index)
                .ok_or_else(|| RuleError::internal("回溯等级上限记录损坏"))?;
            // FlatBuffers 的默认 Key=0 可省略；不能用标量字典索引漏掉这一档。
            let key = level.i64("Key").unwrap_or(0);
            let cap = content_count(level.i64("Value"), "RetroCoinMaxOfLevels.Value")?;
            if !(0..=i32::MAX as i64).contains(&key) {
                return Err(RuleError::internal("回溯等级上限的等级非法"));
            }
            caps.push((key, cap));
        }
        caps.sort_unstable_by_key(|entry| entry.0);
        if caps.is_empty()
            || caps[0].0 != 0
            || caps.windows(2).any(|pair| pair[0].0 == pair[1].0)
        {
            return Err(RuleError::internal("回溯等级上限缺少基础档或含重复等级"));
        }
        Ok(Self {
            initial,
            per_week,
            caps,
        })
    }

    fn cap(&self, level: i64) -> i64 {
        self.caps
            .iter()
            .rev()
            .find(|entry| entry.0 <= level)
            .map(|entry| entry.1)
            .expect("validated level zero cap")
    }
}

fn content_count(value: Option<i64>, label: &str) -> Result<i64, RuleError> {
    value
        .filter(|value| (0..=MAX_COIN).contains(value))
        .ok_or_else(|| RuleError::internal(format!("回溯内容数量非法：{label}")))
}

fn week(now: i64) -> Result<i64, RuleError> {
    if now < 0 {
        return Err(RuleError::bad_request("回溯刷新时间不能早于 Unix epoch"));
    }
    Ok(crate::reset::game_week_key(now))
}

fn partition(state: &PlayerState, key: &str) -> Result<Option<Value>, RuleError> {
    let mut bytes = Vec::new();
    if !state.append_partition_json(key, &mut bytes) {
        return Ok(None);
    }
    dtnext_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| RuleError::internal(format!("回溯相关分区 JSON 损坏：{key}")))
}

fn object(value: Option<Value>, label: &str) -> Result<Map<String, Value>, RuleError> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(RuleError::internal(format!("回溯存档结构损坏：{label}"))),
    }
}

fn stored_count(value: Option<&Value>, label: &str) -> Result<Option<i64>, RuleError> {
    value
        .map(|value| {
            value
                .as_i64()
                .filter(|value| (0..=MAX_COIN).contains(value))
                .ok_or_else(|| RuleError::internal(format!("回溯存档数量非法：{label}")))
        })
        .transpose()
}

fn stored_flag(value: Option<&Value>, label: &str) -> Result<Option<bool>, RuleError> {
    value
        .map(|value| {
            value
                .as_bool()
                .or_else(|| match value.as_i64() {
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    _ => None,
                })
                .ok_or_else(|| RuleError::internal(format!("回溯存档标志非法：{label}")))
        })
        .transpose()
}

struct RetroActivities(Vec<Option<RetroActivity>>);

struct RetroActivity {
    id: String,
    start: i64,
    valid_kind: bool,
    trail: Option<(i64, Vec<String>)>,
}

impl RetroActivities {
    // 只投影内容包常量。开放时间和未知类型的报错时机仍由本次业务时钟决定。
    fn load(pkg: &Package) -> Result<Self, RuleError> {
        let mut ids = pkg.keys(RETRO_TABLE, ACT_LIST)
            .ok_or_else(|| RuleError::internal("回溯内容缺少活动清单"))?;
        ids.sort_unstable();
        let mut activities = Vec::with_capacity(ids.len());
        for id in ids {
            if crate::mainss::is_permanent_block(pkg, &id) {
                continue;
            }
            let Some(act) = pkg.record(RETRO_TABLE, ACT_LIST, &id) else {
                // 保留清单顺序，前面的活动仍按原顺序先检查存档。
                activities.push(None);
                break;
            };
            let start = act.i64("StartTime").unwrap_or(0);
            let kind = pkg.enum_name(RETRO_TYPE, act.i64("Type").unwrap_or(0));
            let valid_kind = matches!(kind, Some("SIDESTORY" | "BRANCHLINE"));
            let trail_start = act.i64("TrailStartTime").unwrap_or(-1);
            let trail = if act.bool("HaveTrail") == Some(true) && trail_start >= 0 {
                Self::trail(pkg, &id, trail_start)
            } else {
                None
            };
            activities.push(Some(RetroActivity { id, start, valid_kind, trail }));
        }
        Ok(Self(activities))
    }

    fn trail(pkg: &Package, id: &str, start: i64) -> Option<(i64, Vec<String>)> {
        // 如 2026-10-29 包的“揭幕者们”已预告轨迹，但没有 RetroTrailList 条目。
        // 缺表、空表或不完整的奖励清单均不播种，保留历史进度。
        let trail = pkg.record(RETRO_TABLE, TRAIL_LIST, id)?;
        let reward_start = trail.i64("TrailStartTime").unwrap_or(start);
        let list = trail.list("TrailRewardList")?;
        if reward_start < 0 || list.is_empty() {
            return None;
        }
        let rewards = (0..list.len())
            .map(|index| {
                list.table(index)?
                    .str("TrailRewardId")
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
            })
            .collect::<Option<Vec<_>>>()?;
        Some((start.max(reward_start), rewards))
    }
}

struct Plan {
    next_open: Option<i64>,
    retro: Map<String, Value>,
    extension: Map<String, Value>,
    retro_changed: bool,
    original_marker: Option<Value>,
    outcome: RetroRefresh,
    opened_blocks: Vec<String>,
    constants: Constants,
}

impl Plan {
    fn changed(&self) -> bool {
        self.retro_changed
            || self.original_marker.as_ref() != self.extension.get("retro")
    }

    fn prepare(self, state: &PlayerState, pkg: &Package, now: i64) -> Result<PlayerState, RuleError> {
        let mut prepared = state.fork();
        if self.retro_changed {
            prepared.set_value(&["retro"], Value::Object(self.retro))?;
        }
        if self.original_marker.as_ref() != self.extension.get("retro") {
            prepared.set_value(&["dnExt"], Value::Object(self.extension))?;
        }
        for id in self.opened_blocks {
            crate::act9d0::seed_retro_stages(&mut prepared, pkg, &id, now)?;
        }
        Ok(prepared)
    }
}

fn build_plan(state: &PlayerState, pkg: &Package, now: i64) -> Result<Plan, RuleError> {
    let current_week = week(now)?;
    let constants = Constants::load(pkg)?;
    let mut retro = object(partition(state, "retro")?, "retro")?;
    let mut extension = object(partition(state, "dnExt")?, "dnExt")?;
    // 本计划只修改 dnExt.retro，保留其他扩展的原值和顺序。
    let original_marker = extension.get_mut("retro").map(Value::take);
    let mut marker = object(original_marker.clone(), "dnExt.retro")?;

    let coin = stored_count(retro.get("coin"), "retro.coin")?;
    let supplement = stored_flag(retro.get("supplement"), "retro.supplement")?;
    let mut blocks = object(retro.get_mut("block").map(Value::take), "retro.block")?;
    let mut trails = object(retro.get_mut("trail").map(Value::take), "retro.trail")?;
    match retro.get("rewardPerm") {
        None | Some(Value::Array(_)) => {}
        Some(_) => return Err(RuleError::internal("回溯存档结构损坏：retro.rewardPerm")),
    }
    let stored_week = marker
        .get("refreshWeek")
        .map(|value| {
            value
                .as_i64()
                .ok_or_else(|| RuleError::internal("回溯周刷新锚非法"))
        })
        .transpose()?;
    if stored_week.is_some_and(|stored| stored > current_week) {
        return Err(RuleError::bad_request("回溯刷新时间早于已记录的游戏周"));
    }

    let mut outcome = RetroRefresh {
        seeded: coin.is_none(),
        weekly_reset: stored_week.is_some_and(|stored| stored < current_week),
        ..RetroRefresh::default()
    };
    let mut opened_blocks = Vec::new();
    let mut next_open: Option<i64> = None;
    let mut remember_open = |ts: i64| next_open = Some(next_open.map_or(ts, |old| old.min(ts)));
    let mut retro_changed = coin.is_none()
        || supplement.is_none()
        || (outcome.weekly_reset && retro.get("supplement") != Some(&Value::Bool(false)))
        || !retro.contains_key("block")
        || !retro.contains_key("trail")
        || !retro.contains_key("rewardPerm");
    let activities = pkg.cached_projection(|| RetroActivities::load(pkg));
    let RetroActivities(records) = activities.as_ref().as_ref().map_err(Clone::clone)?;
    for activity in records {
        let activity = activity.as_ref().ok_or_else(|| RuleError::internal("回溯活动记录损坏"))?;
        if activity.start < 0 {
            continue;
        }
        if activity.start > now {
            remember_open(activity.start);
            continue;
        }
        if !activity.valid_kind {
            return Err(RuleError::internal("回溯内容包含未知活动类型"));
        }
        let id = &activity.id;
        if !blocks.contains_key(id) {
            blocks.insert(id.clone(), json!({"locked": true, "open": false}));
            outcome.added_blocks += 1;
            retro_changed = true;
        }
        if extension.get("act9d0")
            .and_then(|value| value.get("participated"))
            .and_then(|value| value.get(id))
            .and_then(Value::as_bool) == Some(true)
        {
            let block = blocks.get_mut(id).and_then(Value::as_object_mut)
                .ok_or_else(|| RuleError::internal("回溯存档结构损坏：retro.block.<retroId>"))?;
            if stored_flag(block.get("open"), "retro.block.<retroId>.open")? != Some(true) {
                block.insert("locked".into(), Value::Bool(false));
                block.insert("open".into(), Value::Bool(true));
                opened_blocks.push(id.clone());
                retro_changed = true;
            }
        }
        let Some((start, reward_ids)) = &activity.trail else {
            continue;
        };
        if *start > now {
            remember_open(*start);
            continue;
        }
        if !trails.contains_key(id) {
            trails.insert(id.clone(), Value::Object(Map::new()));
            outcome.added_trails += 1;
            retro_changed = true;
        }
        let rewards = trails.get_mut(id).and_then(Value::as_object_mut)
            .ok_or_else(|| RuleError::internal("回溯存档结构损坏：retro.trail.<retroId>"))?;
        for reward in reward_ids {
            if !rewards.contains_key(reward) {
                rewards.insert(reward.clone(), Value::Bool(false));
                retro_changed = true;
            }
        }
    }

    retro.insert(
        "coin".to_string(),
        Value::from(coin.unwrap_or(constants.initial)),
    );
    // 原生默认 false；初始库存与周机会分开，满仓时签到不会消费机会。
    if supplement.is_none() || outcome.weekly_reset {
        retro.insert("supplement".to_string(), Value::Bool(false));
    }
    retro.insert("block".to_string(), Value::Object(blocks));
    retro.insert("trail".to_string(), Value::Object(trails));
    retro
        .entry("rewardPerm".to_string())
        .or_insert_with(|| json!([]));
    for (key, archived) in [("lst", "legacyLst"), ("nst", "legacyNst")] {
        if let Some(value) = retro.remove(key) {
            retro_changed = true;
            match marker.get(archived) {
                Some(existing) if existing != &value => {
                    return Err(RuleError::internal("回溯历史扩展归档冲突"));
                }
                Some(_) => {}
                None => {
                    marker.insert(archived.to_string(), value);
                }
            }
        }
    }
    // 无锚旧档只绑定当前周，不能凭含义未证的 lst/nst 追溯补发。
    marker.insert("refreshWeek".to_string(), Value::from(current_week));
    extension.insert("retro".to_string(), Value::Object(marker));
    let mut plan = Plan {
        next_open,
        retro,
        extension,
        retro_changed,
        original_marker,
        outcome,
        opened_blocks,
        constants,
    };
    plan.outcome.changed = plan.changed();
    Ok(plan)
}

/// 复用已完成补缺的状态。签到领取独立构建计划，不能被此缓存跳过。
pub struct CheckedRetro {
    package: Weak<Package>,
    retro: PartitionStamp,
    marker: ObjectStamp,
    participated: Option<ObjectStamp>,
    checked_at: i64,
    next_open: Option<i64>,
}

pub fn prepare_refresh(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    checked: &mut Option<CheckedRetro>,
) -> Result<Option<PlayerState>, RuleError> {
    let retro = state.partition_stamp("retro");
    let marker = state.object_stamp(&["dnExt", "retro"]);
    let participated = state.object_stamp(&["dnExt", "act9d0", "participated"]);
    if let (Some(last), Some(retro), Some(marker)) = (checked.as_ref(), &retro, &marker) {
        if last.package.as_ptr() == Arc::as_ptr(pkg)
            && now >= last.checked_at
            && last.next_open.is_none_or(|start| now < start)
            && week(now)? == week(last.checked_at)?
            && last.retro.matches(retro)
            && last.marker.matches(marker)
            // 只有对象才能按活动 id 读到参与标记，缺失与非对象均无参与记录。
            && match (&last.participated, &participated) {
                (Some(a), Some(b)) => a.matches(b),
                (None, None) => true,
                _ => false,
            }
        {
            return Ok(None);
        }
    }
    let plan = build_plan(state, pkg, now)?;
    let next_open = plan.next_open;
    let mut prepared = if plan.outcome.changed {
        let seeds_stages = !plan.opened_blocks.is_empty();
        let candidate = plan.prepare(state, pkg, now)?;
        // 开放关卡还会触发其他规则，下一次重新核对其结果。
        if seeds_stages {
            *checked = None;
            return Ok(Some(candidate));
        }
        Some(candidate)
    } else {
        None
    };
    // 补缺和周锚写入已满足本次计划。只记录候选态的标记，提交失败时旧态不能命中。
    let (retro, marker, participated) = match &mut prepared {
        Some(candidate) => (
            candidate.partition_stamp("retro"),
            candidate.object_stamp(&["dnExt", "retro"]),
            candidate.object_stamp(&["dnExt", "act9d0", "participated"]),
        ),
        None => (retro, marker, participated),
    };
    *checked = retro.zip(marker).map(|(retro, marker)| CheckedRetro {
        package: Arc::downgrade(pkg),
        retro,
        marker,
        participated,
        checked_at: now,
        next_open,
    });
    Ok(prepared)
}

/// 成功签到后的自然补充，自包含 refresh；满仓保留机会，实际补入后才置 supplement=true。
///
/// 低等级数量由等级 cap 限定，领取量不超过 RetroCoinPerWeek 和剩余储存空间。
/// 已有超上限库存不截断。调用方必须保证本次确实领取了每日签到奖励。
pub fn claim_on_checkin(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<RetroClaim, RuleError> {
    let mut plan = build_plan(state, pkg, now)?;
    let status = object(partition(state, "status")?, "status")?;
    let level = stored_count(status.get("level"), "status.level")?.unwrap_or(0);
    let cap = plan.constants.cap(level);
    let coin = stored_count(plan.retro.get("coin"), "retro.coin")?.expect("initialized coin");
    let supplement =
        stored_flag(plan.retro.get("supplement"), "retro.supplement")?.expect("initialized supplement");
    let granted = if !supplement && coin < cap {
        plan.constants.per_week.min(cap - coin)
    } else {
        0
    };
    if granted > 0 {
        plan.retro_changed = true;
        plan.retro
            .insert("coin".to_string(), Value::from(coin + granted));
        plan.retro.insert("supplement".to_string(), Value::Bool(true));
        plan.extension
            .get_mut("retro")
            .and_then(Value::as_object_mut)
            .expect("validated retro extension")
            .insert("lastClaimTs".to_string(), Value::from(now));
    }
    let changed = plan.changed();
    let outcome = RetroClaim {
        changed,
        refresh: plan.outcome.clone(),
        granted,
        coin: coin + granted,
        cap,
    };
    if changed {
        *state = plan.prepare(state, pkg, now)?;
    }
    Ok(outcome)
}
