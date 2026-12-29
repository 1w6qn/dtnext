use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{main_entry_cleared, retro, stage_state, MAIN_ENTRY};
use dtnext_rules_core::stage::{prerequisites, FAIL_STATE, PASS_STATE};
use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::{ObjectStamp, PartitionStamp};
use std::sync::{Arc, Weak};
use super::retro::RETRO_TRAIL_LIST;
use std::collections::BTreeMap;

const RETRO_TYPE: &str = "enum__Torappu_RetroType";
const MAX_COIN: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Default)]
pub struct RetroRefresh {
    pub changed: bool,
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
    fn load(pkg: &Package) -> RuleResult<Self> {
        let root = pkg.root(RETRO_TABLE).or_internal("回溯内容缺少根记录")?;
        let initial = content_count(root.i64("InitRetroCoin"), "InitRetroCoin")?;
        let per_week = content_count(root.i64("RetroCoinPerWeek"), "RetroCoinPerWeek")?;
        let levels = root.list("RetroCoinMaxOfLevels").or_internal("回溯内容缺少等级上限")?;
        let mut caps = Vec::with_capacity(levels.len());
        for index in 0..levels.len() {
            let level = levels.table(index).or_internal("回溯等级上限记录损坏")?;
            let key = content_count(level.i64("Key"), "RetroCoinMaxOfLevels.Key")?;
            let cap = content_count(level.i64("Value"), "RetroCoinMaxOfLevels.Value")?;
            caps.push((key, cap));
        }
        caps.sort_unstable_by_key(|entry| entry.0);
        RuleError::internal_if(
            caps.is_empty() || caps[0].0 != 0 || caps.windows(2).any(|pair| pair[0].0 == pair[1].0),
            "回溯等级上限缺少基础档或含重复等级",
        )?;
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

fn content_count(value: Option<i64>, label: &str) -> RuleResult<i64> {
    value
        .filter(|value| (0..=MAX_COIN).contains(value))
        .ok_or_else(|| RuleError::internal(format!("回溯内容数量非法：{label}")))
}

fn week(now: i64) -> RuleResult<i64> {
    RuleError::reject_if(now < 0, "回溯刷新时间不能早于 Unix epoch")?;
    Ok(crate::reset::game_week_key(now))
}

fn partition(state: &PlayerState, key: &str) -> RuleResult<Option<Value>> {
    let mut bytes = Vec::new();
    if !state.append_partition_json(key, &mut bytes) {
        return Ok(None);
    }
    dtnext_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| RuleError::internal(format!("回溯相关分区 JSON 损坏：{key}")))
}

fn object(value: Option<Value>, label: &str) -> RuleResult<Map<String, Value>> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(RuleError::internal(format!("回溯存档结构损坏：{label}"))),
    }
}

fn stored_count(value: Option<&Value>, label: &str) -> RuleResult<Option<i64>> {
    value
        .map(|value| {
            value
                .as_i64()
                .filter(|value| (0..=MAX_COIN).contains(value))
                .ok_or_else(|| RuleError::internal(format!("回溯存档数量非法：{label}")))
        })
        .transpose()
}

fn stored_flag(value: Option<&Value>, label: &str) -> RuleResult<Option<bool>> {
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

struct RetroActivities(Vec<RetroActivity>);

#[derive(Default)]
struct Stages {
    all: Vec<String>,
    entries: Vec<String>,
}

struct RetroActivity {
    id: String,
    start: i64,
    stages: Stages,
    trail: Option<(i64, Vec<String>)>,
}

impl RetroActivities {
    fn load(pkg: &Package) -> RuleResult<Self> {
        let mut ids = pkg.keys(RETRO_TABLE, RETRO_ACT_LIST).or_internal("回溯内容缺少活动清单")?;
        ids.sort_unstable();
        let mut by_archive: BTreeMap<&str, Stages> = BTreeMap::new();
        let mut stages = pkg.keys(RETRO_TABLE, RETRO_STAGE_LIST).or_internal("回溯内容缺少关卡清单")?;
        stages.sort_unstable();
        for stage in stages {
            let owner = retro::linked_archive(pkg, &stage).or_internal("回溯关卡缺少活动归属")?;
            let row = pkg.retro_stage(&stage).or_internal("回溯关卡配置缺失")?;
            let mut conditions = prerequisites(pkg, &row).or_internal("回溯关卡前置条件无效")?;
            let group = by_archive.entry(owner).or_default();
            if conditions.all(|(id, need)| id == MAIN_ENTRY && need <= PASS_STATE) {
                group.entries.push(stage.clone());
            }
            group.all.push(stage);
        }
        let mut activities = Vec::with_capacity(ids.len());
        for id in ids {
            if crate::mainss::is_permanent_block(pkg, &id) {
                continue;
            }
            let act = pkg.retro_activity(&id).or_internal("回溯活动记录损坏")?;
            let start = act.require_i64("StartTime")?;
            let kind = act.require_enum("Type", RETRO_TYPE)?;
            RuleError::internal_if(!matches!(kind, "SIDESTORY" | "BRANCHLINE"), "回溯内容包含未知活动类型")?;
            let trail_start = act.require_i64("TrailStartTime")?;
            let trail = if act.require_bool("HaveTrail")? && trail_start >= 0 {
                Self::trail(pkg, &id, trail_start)
            } else {
                None
            };
            let stages = by_archive.remove(id.as_str()).or_internal("回溯活动缺少关联关卡")?;
            activities.push(RetroActivity { id, start, stages, trail });
        }
        Ok(Self(activities))
    }

    fn trail(pkg: &Package, id: &str, start: i64) -> Option<(i64, Vec<String>)> {
        // 活动可能已预告但尚无完整的 RetroTrailList，不能提前建立奖励进度。
        let trail = pkg.record(RETRO_TABLE, RETRO_TRAIL_LIST, id)?;
        let reward_start = trail.i64("TrailStartTime")?;
        let list = trail.list("TrailRewardList")?;
        if reward_start < 0 || list.is_empty() {
            return None;
        }
        let rewards = (0..list.len())
            .map(|index| {
                list.table(index)?.nonempty_str("TrailRewardId")
                    .map(str::to_owned)
            })
            .collect::<Option<Vec<_>>>()?;
        Some((start.max(reward_start), rewards))
    }
}

struct Plan {
    next_check: i64,
    retro: Map<String, Value>,
    marker: Map<String, Value>,
    retro_changed: bool,
    original_marker: Option<Value>,
    outcome: RetroRefresh,
    opened_blocks: Vec<String>,
    entry_stages: Vec<String>,
    constants: Constants,
}

impl Plan {
    fn marker_changed(&self) -> bool {
        self.original_marker.as_ref().and_then(Value::as_object) != Some(&self.marker)
    }

    fn changed(&self) -> bool {
        self.retro_changed || self.marker_changed() || !self.entry_stages.is_empty()
    }

    fn prepare(self, state: &PlayerState, pkg: &Package, now: i64) -> RuleResult<PlayerState> {
        let mut prepared = state.fork();
        let marker_changed = self.marker_changed();
        if self.retro_changed {
            prepared.set_value(&["retro"], Value::Object(self.retro))?;
        }
        if marker_changed {
            prepared.set_value(&["dnExt", "retro"], Value::Object(self.marker))?;
        }
        for stage in self.entry_stages {
            prepared.seed_dungeon_stage(&stage)?;
        }
        for id in self.opened_blocks {
            crate::act9d0::seed_retro_stages(&mut prepared, pkg, &id, now)?;
        }
        Ok(prepared)
    }
}

fn write_flag(object: &mut Map<String, Value>, key: &str, on: bool) -> bool {
    let value = i64::from(on);
    if object.get(key).and_then(Value::as_i64) == Some(value) {
        return false;
    }
    object.insert(key.to_owned(), Value::from(value));
    true
}

fn next_sync(now: i64) -> i64 {
    dtnext_rules_core::reset::game_day_start_from_key(crate::reset::game_day_key(now) + 1)
}

fn future_period(state: &mut PlayerState, now: i64) -> bool {
    state.get_i64(&["retro", "lst"]).is_some_and(|ts| ts > now)
        || state.get_i64(&["dnExt", "retro", "refreshWeek"]).is_some_and(|wk| wk > crate::reset::game_week_key(now))
}

pub fn sync_status(state: &mut PlayerState, now: i64) -> RuleResult {
    if future_period(state, now) { return Ok(()); }
    state.set_i64(&["retro", "lst"], now)?;
    state.set_i64(&["retro", "nst"], next_sync(now))?;
    Ok(())
}

fn build_plan(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Plan> {
    let current_week = week(now)?;
    let constants = Constants::load(pkg)?;
    let mut retro = object(partition(state, "retro")?, "retro")?;
    RuleError::internal_if(state.contains(&["dnExt"]) && state.object_len(&["dnExt"]).is_none(), "回溯存档结构损坏：dnExt")?;
    let original_marker = state.get(&["dnExt", "retro"]);
    let participated = state.get(&["dnExt", "act9d0", "participated"]);
    let mut marker = object(original_marker.clone(), "dnExt.retro")?;

    let last_sync = retro.get("lst").and_then(Value::as_i64).filter(|&ts| ts > 0);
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
            value.as_i64().or_internal("回溯周刷新锚非法")
        })
        .transpose()?
        .or_else(|| last_sync.map(crate::reset::game_week_key));
    RuleError::reject_if(stored_week.is_some_and(|stored| stored > current_week), "回溯刷新时间早于已记录的游戏周")?;

    let mut outcome = RetroRefresh {
        seeded: coin.is_none(),
        weekly_reset: stored_week.is_some_and(|stored| stored < current_week),
        ..RetroRefresh::default()
    };
    let mut opened_blocks = Vec::new();
    let mut entry_stages = Vec::new();
    let entered = main_entry_cleared(state);
    let mut next_check = next_sync(now);
    let mut remember_open = |ts: i64| next_check = next_check.min(ts);
    let mut retro_changed = coin.is_none()
        || retro.get("supplement").and_then(Value::as_i64).is_none()
        || (outcome.weekly_reset && supplement == Some(true))
        || !retro.contains_key("block")
        || !retro.contains_key("trail")
        || !retro.contains_key("rewardPerm");
    let activities = pkg.cached_projection(|| RetroActivities::load(pkg));
    let RetroActivities(records) = activities.as_ref().as_ref().map_err(Clone::clone)?;
    for activity in records {
        if activity.start < 0 {
            continue;
        }
        if activity.start > now {
            remember_open(activity.start);
            continue;
        }
        let id = &activity.id;
        let missing = !blocks.contains_key(id);
        let block = blocks.entry(id.clone()).or_insert_with(|| json!({}))
            .as_object_mut().or_internal("回溯存档结构损坏：retro.block.<retroId>")?;
        let was_open = stored_flag(block.get("open"), "retro.block.<retroId>.open")? == Some(true);
        let was_locked = stored_flag(block.get("locked"), "retro.block.<retroId>.locked")?.unwrap_or(true);
        let participated = participated.as_ref().and_then(|all| all.get(id)).and_then(Value::as_bool) == Some(true)
            || (!was_open && was_locked && activity.stages.all.iter().any(|stage| stage_state(state, stage) >= FAIL_STATE));
        let locked = was_locked && !participated;
        if missing {
            outcome.added_blocks += 1;
        }
        if !locked && (was_locked || !was_open) {
            opened_blocks.push(id.clone());
        }
        retro_changed |= write_flag(block, "open", true);
        retro_changed |= write_flag(block, "locked", locked);
        // 入口条目随 1-10 开放，个人锁只控制开战与领奖。
        if entered {
            if let Some(end) = retro::edition_play_end(pkg, id, now) {
                remember_open(end.saturating_add(1));
            } else {
                for stage in &activity.stages.entries {
                    if !state.contains(&["dungeon", "stages", stage]) {
                        entry_stages.push(stage.clone());
                    }
                }
            }
        }
        let (start, reward_ids) = some_or!(&activity.trail, continue);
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
            .or_internal("回溯存档结构损坏：retro.trail.<retroId>")?;
        for reward in reward_ids {
            let claimed = stored_flag(rewards.get(reward), "retro.trail.<retroId>.<rewardId>")?.unwrap_or(false);
            retro_changed |= write_flag(rewards, reward, claimed);
        }
    }

    retro.insert(
        "coin".to_string(),
        Value::from(coin.unwrap_or(constants.initial)),
    );
    write_flag(&mut retro, "supplement", supplement == Some(true) && !outcome.weekly_reset);
    retro.insert("block".to_string(), Value::Object(blocks));
    retro.insert("trail".to_string(), Value::Object(trails));
    retro
        .entry("rewardPerm".to_string())
        .or_insert_with(|| json!([]));
    if last_sync.is_none() || retro.get("nst").and_then(Value::as_i64).is_none_or(|ts| ts <= now) {
        retro.insert("lst".into(), Value::from(now));
        retro.insert("nst".into(), Value::from(next_sync(now)));
        retro_changed = true;
    }
    if let Some(next) = retro.get("nst").and_then(Value::as_i64) {
        next_check = next_check.min(next);
    }
    marker.insert("refreshWeek".to_string(), Value::from(current_week));
    let mut plan = Plan {
        next_check,
        retro,
        marker,
        retro_changed,
        original_marker,
        outcome,
        opened_blocks,
        entry_stages,
        constants,
    };
    plan.outcome.changed = plan.changed();
    Ok(plan)
}

/// 复用已完成补缺的状态。签到领取独立构建计划，不能被此缓存跳过。
pub struct CheckedRetro {
    package: Weak<Package>,
    retro: PartitionStamp,
    stages: ObjectStamp,
    marker: ObjectStamp,
    participated: Option<ObjectStamp>,
    checked_at: i64,
    next_check: i64,
}

pub fn prepare_refresh(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    checked: &mut Option<CheckedRetro>,
) -> RuleResult<Option<PlayerState>> {
    if future_period(state, now) { return Ok(None); }
    let retro = state.partition_stamp("retro");
    let stages = state.object_stamp(&["dungeon", "stages"]);
    let marker = state.object_stamp(&["dnExt", "retro"]);
    let participated = state.object_stamp(&["dnExt", "act9d0", "participated"]);
    if let (Some(last), Some(retro), Some(stages), Some(marker)) = (checked.as_ref(), &retro, &stages, &marker) {
        if last.package.as_ptr() == Arc::as_ptr(pkg)
            && now >= last.checked_at
            && now < last.next_check
            && last.stages.matches(stages)
            && last.retro.matches(retro)
            && last.marker.matches(marker)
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
    let next_check = plan.next_check;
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
    let after = prepared.as_mut().unwrap_or(state);
    let retro = after.partition_stamp("retro");
    let stages = after.object_stamp(&["dungeon", "stages"]);
    let marker = after.object_stamp(&["dnExt", "retro"]);
    let participated = after.object_stamp(&["dnExt", "act9d0", "participated"]);
    *checked = retro.zip(stages).zip(marker).map(|((retro, stages), marker)| CheckedRetro {
        package: Arc::downgrade(pkg),
        retro,
        stages,
        marker,
        participated,
        checked_at: now,
        next_check,
    });
    Ok(prepared)
}

pub fn claim_on_checkin(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<RetroClaim> {
    let mut plan = build_plan(state, pkg, now)?;
    let status = object(partition(state, "status")?, "status")?;
    let level = stored_count(status.get("level"), "status.level")?.unwrap_or(0);
    // 曲谱随第十五章上线，此前各等级的自然储存上限均为 2，每周只补 1 个。
    let before_storylines = pkg.activity_info("act2mainss")
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now < start);
    let (cap, per_week) = if before_storylines {
        (2, 1)
    } else {
        (plan.constants.cap(level), plan.constants.per_week)
    };
    let coin = stored_count(plan.retro.get("coin"), "retro.coin")?.expect("initialized coin");
    let supplement =
        stored_flag(plan.retro.get("supplement"), "retro.supplement")?.expect("initialized supplement");
    let granted = if !supplement && coin < cap {
        per_week.min(cap - coin)
    } else {
        0
    };
    if granted > 0 {
        plan.retro_changed = true;
        plan.retro
            .insert("coin".to_string(), Value::from(coin + granted));
        write_flag(&mut plan.retro, "supplement", true);
        plan.marker.insert("lastClaimTs".to_string(), Value::from(now));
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
