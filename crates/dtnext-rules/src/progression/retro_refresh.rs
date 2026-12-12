//! 回溯的内容补缺、周领取机会和成功签到后的结晶领取。
//!
//! 原生 `supplement=true` 表示本周已经补充（没有领取机会），不是“可以领取”。
//! 周锚属于服务端状态，放在 dnExt.retro；旧 lst/nst 只无损归档，不解释其含义。
//! 主线活动常驻章节由活动规则投影，其余回溯块使用事相结晶解锁。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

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

/// 04:00 UTC+8 的游戏周序号，1970-01-01 为星期四，故加三日对齐星期一。
fn week(now: i64) -> Result<i64, RuleError> {
    if now < 0 {
        return Err(RuleError::bad_request("回溯刷新时间不能早于 Unix epoch"));
    }
    Ok(((i128::from(now) + 4 * 3600 + 3 * 86_400) / (7 * 86_400)) as i64)
}

fn partition(state: &mut PlayerState, key: &str) -> Result<Option<Value>, RuleError> {
    // get() 对损坏根的解析可能消费缓冲，先通过无副作用字节接口检查。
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

struct Plan {
    retro: Map<String, Value>,
    extension: Map<String, Value>,
    original_retro: Option<Value>,
    original_marker: Option<Value>,
    outcome: RetroRefresh,
    opened_blocks: Vec<String>,
    constants: Constants,
}

impl Plan {
    fn changed(&self) -> bool {
        self.original_retro.as_ref().and_then(Value::as_object) != Some(&self.retro)
            || self.original_marker.as_ref() != self.extension.get("retro")
    }

    fn commit(self, state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
        // 直接调用规则时也不允许第二次写入失败留下半个刷新。
        let mut prepared = state.fork();
        if self.original_retro.as_ref().and_then(Value::as_object) != Some(&self.retro) {
            prepared.set_value(&["retro"], Value::Object(self.retro))?;
        }
        if self.original_marker.as_ref() != self.extension.get("retro") {
            prepared.set_value(&["dnExt"], Value::Object(self.extension))?;
        }
        for id in self.opened_blocks {
            crate::act9d0::seed_retro_stages(&mut prepared, pkg, &id, now)?;
        }
        *state = prepared;
        Ok(())
    }
}

fn build_plan(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<Plan, RuleError> {
    let current_week = week(now)?;
    let constants = Constants::load(pkg)?;
    let original_retro = partition(state, "retro")?;
    let mut retro = object(original_retro.clone(), "retro")?;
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
    let mut ids = pkg
        .keys(RETRO_TABLE, ACT_LIST)
        .ok_or_else(|| RuleError::internal("回溯内容缺少活动清单"))?;
    ids.sort_unstable();
    for id in ids {
        if crate::mainss::is_permanent_block(pkg, &id) {
            continue;
        }
        let act = pkg
            .record(RETRO_TABLE, ACT_LIST, &id)
            .ok_or_else(|| RuleError::internal("回溯活动记录损坏"))?;
        let start = act.i64("StartTime").unwrap_or(0);
        if start < 0 || start > now {
            continue;
        }
        let kind = pkg.enum_name(RETRO_TYPE, act.i64("Type").unwrap_or(0));
        if !matches!(kind, Some("SIDESTORY" | "BRANCHLINE")) {
            return Err(RuleError::internal("回溯内容包含未知活动类型"));
        }
        if !blocks.contains_key(&id) {
            blocks.insert(id.clone(), json!({"locked": true, "open": false}));
            outcome.added_blocks += 1;
        }
        if extension.get("act9d0")
            .and_then(|value| value.get("participated"))
            .and_then(|value| value.get(&id))
            .and_then(Value::as_bool) == Some(true)
        {
            let mut block = object(blocks.get(&id).cloned(), "retro.block.<retroId>")?;
            if stored_flag(block.get("open"), "retro.block.<retroId>.open")? != Some(true) {
                block.insert("locked".into(), Value::Bool(false));
                block.insert("open".into(), Value::Bool(true));
                blocks.insert(id.clone(), Value::Object(block));
                opened_blocks.push(id.clone());
            }
        }
        let trail_start = act.i64("TrailStartTime").unwrap_or(-1);
        if act.bool("HaveTrail") != Some(true) || trail_start < 0 || trail_start > now {
            continue;
        }
        // 活动清单可提前声明 HaveTrail/开放时间，而当前包尚未包含轨迹奖励表。
        // 如 2026-10-29 包的“揭幕者们”声明 11-16 开放，但没有 RetroTrailList 条目。
        // 业务时钟越过预告时间不能让全服同步/签到失败；只补当前包实际可用的轨迹。
        let Some(trail) = pkg.record(RETRO_TABLE, TRAIL_LIST, &id) else {
            continue;
        };
        let reward_start = trail.i64("TrailStartTime").unwrap_or(trail_start);
        if reward_start < 0 || reward_start > now {
            continue;
        }
        let Some(list) = trail.list("TrailRewardList") else {
            continue;
        };
        // 先完整验证该轨迹，再补标记；空/不完整内容不创建半套轨迹或覆盖历史进度。
        let reward_ids: Option<Vec<&str>> = (0..list.len())
            .map(|index| {
                list.table(index)
                    .and_then(|entry| entry.str("TrailRewardId"))
                    .filter(|id| !id.is_empty())
            })
            .collect();
        let Some(reward_ids) = reward_ids.filter(|ids| !ids.is_empty()) else {
            continue;
        };
        let existed = trails.contains_key(&id);
        let mut rewards = object(trails.get_mut(&id).map(Value::take), "retro.trail.<retroId>")?;
        for reward in reward_ids {
            rewards
                .entry(reward.to_string())
                .or_insert(Value::Bool(false));
        }
        trails.insert(id, Value::Object(rewards));
        if !existed {
            outcome.added_trails += 1;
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
        retro,
        extension,
        original_retro,
        original_marker,
        outcome,
        opened_blocks,
        constants,
    };
    plan.outcome.changed = plan.changed();
    Ok(plan)
}

/// 按官方内容补齐缺失块/轨迹，周一 04:00（UTC+8）重置一次不累计的领取机会。
///
/// 原有块/领奖进度不覆盖；未到 StartTime 的内容不播种。未知周锚的旧档本次只建立锚。
pub fn refresh(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<RetroRefresh, RuleError> {
    let plan = build_plan(state, pkg, now)?;
    let outcome = plan.outcome.clone();
    if outcome.changed {
        plan.commit(state, pkg, now)?;
    }
    Ok(outcome)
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
        plan.commit(state, pkg, now)?;
    }
    Ok(outcome)
}
