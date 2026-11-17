//! 2019 年初代危机合约的显式归档规则。
//!
//! 当前内容包没有可执行的旧活动内容；默认关闭，不能借用普通战斗、理智、任务或奖励。
//! PRTS 目录只提供历史语义，`archive:` 合约别名不是官方 wire runeId，也不代表已恢复
//! 客户端战斗效果。归档日由配置显式传入，不读取系统时钟、不改变全服业务时间。
//! 原生可证存档位于 activity.TYPE_ACT5D1.act5d1.runeStage，隐藏上下文和归档记录
//! 则只写 dnExt.runeArchive；不臆造活动货币、归档合约到原生标识的映射或日程字段。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::ext::{ext_get, ext_set};
use crate::RuleError;

const ACTIVITY_ID: &str = "act5d1";
const ARCHIVE: &str = "runeArchive";
const PENDING: &str = "pending";
const CATALOG: &str = include_str!("../../../data/rune/act5d1.json");

/// 只读内嵌归档目录；None 表示未启用旧活动，所有写端点明确拒绝。
#[derive(Debug, Clone)]
pub struct Tables {
    day: Option<u8>,
    stages: BTreeMap<String, Stage>,
    periods: BTreeMap<String, BTreeMap<u8, String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    schema_version: u8,
    activity_id: String,
    key_kind: String,
    stages: Vec<Stage>,
    rotations: Vec<Rotation>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum StageKind {
    Daily,
    Permanent,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stage {
    stage_id: String,
    kind: StageKind,
    days: Vec<u8>,
    runes: Vec<Rune>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rotation {
    stage_id: String,
    days: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rune {
    id: String,
    score: i64,
    group: String,
    unlock_day: u8,
    days: Vec<u8>,
    assist: bool,
}

#[derive(Debug)]
struct Selection {
    score: i64,
    has_assist: bool,
}

impl Tables {
    /// 编译期包含研究目录，不在规则执行时读文件。目录错误使启动失败，不能静默容错计分。
    pub fn bundled(day: Option<u8>) -> anyhow::Result<Self> {
        if day.is_some_and(|day| !(1..=14).contains(&day)) {
            bail!("初代危机合约归档日必须为 1..=14");
        }
        let catalog: Catalog = serde_json::from_str(CATALOG).context("解析初代危机合约归档目录")?;
        if catalog.schema_version != 1
            || catalog.activity_id != ACTIVITY_ID
            || catalog.key_kind != "prtsSemantic"
        {
            bail!("初代危机合约归档目录版本、活动或标识类别不符");
        }
        let mut stages = BTreeMap::new();
        for stage in catalog.stages {
            if stage.stage_id.is_empty() || !valid_days(&stage.days) || stage.runes.is_empty() {
                bail!("初代危机合约归档关卡配置非法：{}", stage.stage_id);
            }
            let mut ids = BTreeSet::new();
            for rune in &stage.runes {
                if !rune.id.starts_with("archive:")
                    || !ids.insert(rune.id.as_str())
                    || !(0..=3).contains(&rune.score)
                    || rune.group.is_empty()
                    || !(1..=14).contains(&rune.unlock_day)
                    || !valid_days(&rune.days)
                    || rune.days.iter().any(|day| !stage.days.contains(day))
                    || rune.assist != (rune.score == 0)
                {
                    bail!("初代危机合约归档合约配置非法：{}", rune.id);
                }
            }
            let stage_id = stage.stage_id.clone();
            if stages.insert(stage_id.clone(), stage).is_some() {
                bail!("初代危机合约归档关卡重复：{stage_id}");
            }
        }
        if stages.is_empty() {
            bail!("初代危机合约归档目录没有关卡");
        }
        let mut periods: BTreeMap<String, BTreeMap<u8, String>> = BTreeMap::new();
        for rotation in catalog.rotations {
            let stage = stages
                .get(&rotation.stage_id)
                .filter(|stage| stage.kind == StageKind::Daily)
                .ok_or_else(|| anyhow::anyhow!("初代危机合约归档轮换关卡非法"))?;
            if !valid_days(&rotation.days) {
                bail!("初代危机合约归档轮换日期非法");
            }
            let period = rotation.days.iter().min().unwrap().to_string();
            let stage_periods = periods.entry(rotation.stage_id).or_default();
            for day in rotation.days {
                if !stage.days.contains(&day) || stage_periods.insert(day, period.clone()).is_some()
                {
                    bail!("初代危机合约归档轮换日期越界或重复");
                }
            }
        }
        for (stage_id, stage) in &stages {
            match stage.kind {
                StageKind::Permanent => {
                    periods.insert(
                        stage_id.clone(),
                        stage
                            .days
                            .iter()
                            .map(|day| (*day, "season".to_string()))
                            .collect(),
                    );
                }
                StageKind::Daily => {
                    if !periods.get(stage_id).is_some_and(|periods| {
                        periods.len() == stage.days.len()
                            && stage.days.iter().all(|day| periods.contains_key(day))
                    }) {
                        bail!("初代危机合约归档每日关卡缺少轮换周期：{stage_id}");
                    }
                }
            }
        }
        Ok(Self {
            day,
            stages,
            periods,
        })
    }

    pub fn day(&self) -> Option<u8> {
        self.day
    }

    fn enabled_day(&self) -> Result<u8, RuleError> {
        self.day
            .ok_or_else(|| RuleError::bad_request("初代危机合约当前不可用；需显式启用历史归档日"))
    }

    /// 本地归档按 PRTS 轮换分期：首轮 day 1/2 共用 "1"，常驻整季共用 "season"。
    /// 尚无官服重置抓包，不能据此声称已恢复原生 schedule 或重置算法。
    fn period(&self, day: u8, stage_id: &str) -> Result<&str, RuleError> {
        self.periods
            .get(stage_id)
            .and_then(|periods| periods.get(&day))
            .map(String::as_str)
            .ok_or_else(|| RuleError::bad_request("该关卡不在初代危机合约归档当日轮换中"))
    }

    fn selection(&self, day: u8, stage_id: &str, ids: &[String]) -> Result<Selection, RuleError> {
        let stage = self
            .stages
            .get(stage_id)
            .filter(|stage| stage.days.contains(&day))
            .ok_or_else(|| RuleError::bad_request("该关卡不在初代危机合约归档当日开放"))?;
        let mut selected_ids = BTreeSet::new();
        let mut groups = BTreeSet::new();
        let mut score = 0_i64;
        let mut has_assist = false;
        for id in ids {
            if !selected_ids.insert(id.as_str()) {
                return Err(RuleError::bad_request("不能重复选择同一归档合约"));
            }
            let rune = stage
                .runes
                .iter()
                .find(|rune| &rune.id == id)
                .ok_or_else(|| {
                    RuleError::bad_request("未知归档合约；须使用目录中的 archive: 别名")
                })?;
            if day < rune.unlock_day || !rune.days.contains(&day) {
                return Err(RuleError::bad_request(
                    "所选归档合约尚未解锁或不在当日组合中",
                ));
            }
            if !groups.insert(rune.group.as_str()) {
                return Err(RuleError::bad_request("不能同时选择互斥的归档合约"));
            }
            score = score
                .checked_add(rune.score)
                .ok_or_else(|| RuleError::internal("归档合约分值溢出"))?;
            has_assist |= rune.assist;
        }
        // 支援合约只用于体验，不产生风险纪录；不是把 0 分支援与负面合约简单相加。
        // 这是归档的保守计分边界，不声称已恢复原生 isPractice 的全部判定逻辑。
        Ok(Selection {
            score: if has_assist { 0 } else { score },
            has_assist,
        })
    }
}

fn valid_days(days: &[u8]) -> bool {
    !days.is_empty()
        && days.iter().all(|day| (1..=14).contains(day))
        && days.iter().copied().collect::<BTreeSet<_>>().len() == days.len()
}

/// 原生 /rune/battleStart 请求中与归档边界有关的字段。
pub struct StartRequest<'a> {
    pub stage_id: Option<&'a str>,
    pub runes: &'a [String],
    pub is_practice: bool,
    pub use_practice_ticket: bool,
    pub squad: &'a Value,
    pub assist_friend: &'a Value,
    pub is_replay: bool,
}

/// score 为本次合法通关的归档风险值；from/to 是本地最高分前后投影。
#[derive(Debug, Clone)]
pub struct Finish {
    pub result: i64,
    pub score: i64,
    pub from: i64,
    pub to: i64,
}

fn archive_root(state: &mut PlayerState) -> Result<Map<String, Value>, RuleError> {
    match ext_get(state, &[ARCHIVE]) {
        None => Ok(Map::new()),
        Some(Value::Object(root)) => Ok(root),
        Some(_) => Err(RuleError::internal("初代危机合约归档扩展状态损坏")),
    }
}

/// 只在隐藏分区创建开局凭证；不触碰普通 battle/dungeon、理智、演习券、任务和奖励。
pub fn battle_start(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    request: StartRequest<'_>,
    battle_id: &str,
) -> Result<(), RuleError> {
    let day = tables.enabled_day()?;
    // 2019 年官方活动公告要求通关主线 1-10；归档只替代日历，不绕过玩家开启条件。
    if state
        .get(&["dungeon", "stages", "main_01-10", "state"])
        .and_then(|rank| rank.as_i64())
        .unwrap_or(0)
        < 2
    {
        return Err(RuleError::bad_request("初代危机合约需要先通关主线 1-10"));
    }
    let stage_id = request
        .stage_id
        .filter(|stage_id| !stage_id.is_empty())
        .ok_or_else(|| RuleError::bad_request("初代危机合约归档开局缺少 stageId"))?;
    if battle_id.is_empty() {
        return Err(RuleError::internal("初代危机合约归档开局未分配 battleId"));
    }
    if request.is_replay || request.use_practice_ticket {
        return Err(RuleError::bad_request(
            "初代危机合约归档不支持回放或消耗演习券",
        ));
    }
    if (!request.squad.is_object() && !request.squad.is_null())
        || (!request.assist_friend.is_object() && !request.assist_friend.is_null())
    {
        return Err(RuleError::bad_request(
            "初代危机合约归档编队或助战字段形状非法",
        ));
    }
    let selection = tables.selection(day, stage_id, request.runes)?;
    let period = tables.period(day, stage_id)?;
    let mut root = archive_root(state)?;
    if root.get(PENDING).is_some_and(|value| !value.is_null()) {
        return Err(RuleError::bad_request("已有未结束的初代危机合约归档战斗"));
    }
    if root
        .get("last")
        .and_then(|last| last.get("battleId"))
        .and_then(Value::as_str)
        == Some(battle_id)
    {
        return Err(RuleError::bad_request("初代危机合约归档 battleId 已结算"));
    }
    let login_time = crate::tower::login_time_of(state);
    root.insert(
        PENDING.to_string(),
        json!({
            "activityId": ACTIVITY_ID,
            "battleId": battle_id,
            "stageId": stage_id,
            "day": day,
            "period": period,
            "runes": request.runes,
            "score": selection.score,
            "hasAssist": selection.has_assist,
            "isPractice": request.is_practice,
            "loginTime": login_time,
            "squad": request.squad,
            "assistFriend": request.assist_friend,
            "ts": now,
        }),
    );
    ext_set(state, &[ARCHIVE], Value::Object(root))?;
    Ok(())
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, RuleError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::internal(format!("初代危机合约归档凭证缺少 {key}")))
}

fn required_i64(value: &Value, key: &str) -> Result<i64, RuleError> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal(format!("初代危机合约归档凭证缺少 {key}")))
}

/// 解密、身份和完整性校验全部通过后才消费凭证；失败/撤退不推进最高分。
///
/// 日切采用开局时保存的归档日，不要求结算时仍是同一天。调用方在 fork 上执行并将响应、
/// 变更凭据原子提交；规则本身在全部业务校验完成后才开始写状态。
pub fn battle_finish(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    data: Option<&str>,
) -> Result<Finish, RuleError> {
    tables.enabled_day()?;
    let mut root = archive_root(state)?;
    let pending = root
        .get(PENDING)
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| RuleError::bad_request("没有可结算的初代危机合约归档战斗"))?;
    if required_str(&pending, "activityId")? != ACTIVITY_ID {
        return Err(RuleError::bad_request("初代危机合约归档战斗模式不符"));
    }
    let battle_id = required_str(&pending, "battleId")?;
    let stage_id = required_str(&pending, "stageId")?;
    let day = u8::try_from(required_i64(&pending, "day")?)
        .ok()
        .filter(|day| (1..=14).contains(day))
        .ok_or_else(|| RuleError::internal("初代危机合约归档凭证日期非法"))?;
    let runes: Vec<String> = serde_json::from_value(
        pending
            .get("runes")
            .cloned()
            .ok_or_else(|| RuleError::internal("初代危机合约归档凭证缺少 runes"))?,
    )
    .map_err(|_| RuleError::internal("初代危机合约归档凭证 runes 形状非法"))?;
    let selection = tables.selection(day, stage_id, &runes)?;
    let period = tables.period(day, stage_id)?;
    if required_i64(&pending, "score")? != selection.score
        || pending.get("hasAssist").and_then(Value::as_bool) != Some(selection.has_assist)
    {
        return Err(RuleError::internal("初代危机合约归档凭证与目录不一致"));
    }
    let is_practice = pending
        .get("isPractice")
        .and_then(Value::as_bool)
        .ok_or_else(|| RuleError::internal("初代危机合约归档凭证缺少 isPractice"))?;
    let login_time = required_i64(&pending, "loginTime")?;
    let payload = data
        .filter(|payload| !payload.is_empty())
        .ok_or_else(|| RuleError::bad_request("初代危机合约归档结算缺少加密 data"))?;
    let report = crate::tower::decrypt_battle_data(payload, login_time)
        .map_err(|_| RuleError::bad_request("初代危机合约归档战报解密失败"))?;
    if report.get("battleId").and_then(Value::as_str) != Some(battle_id) {
        return Err(RuleError::bad_request("初代危机合约归档 battleId 不符"));
    }
    let complete_state = report
        .get("completeState")
        .and_then(Value::as_i64)
        .filter(|rank| (1..=3).contains(rank))
        .ok_or_else(|| RuleError::bad_request("初代危机合约归档 completeState 非法"))?;
    // PlayerBattleRank.COMPLETE=3；合法但未完美完成的 1/2 均不产生合约纪录。
    let passed = complete_state == 3;
    let score = if passed { selection.score } else { 0 };
    let eligible = passed && !is_practice && !selection.has_assist;
    let stage_path = [
        "activity",
        "TYPE_ACT5D1",
        ACTIVITY_ID,
        "runeStage",
        stage_id,
    ];
    let previous_stage = if eligible {
        state.get(&stage_path)
    } else {
        None
    };
    if previous_stage
        .as_ref()
        .is_some_and(|value| !value.is_object())
    {
        return Err(RuleError::internal("初代危机合约原生关卡存档损坏"));
    }
    // 本归档期未有纪录时从零起步，不把 native scores 的历史/其它周期值当成当前最高分。
    let previous_score = record_best(&root, stage_id, period)?.unwrap_or(0);
    let next_score = if eligible {
        previous_score.max(score)
    } else {
        previous_score
    };
    // 原生客户端可证 isNewRecord=(to>from)，无法证明服务器原始来源；这里只将
    // 本归档周期最高风险前后值投影到 from/to，不冒充官服积分/兑换货币或重置语义。
    let finish = Finish {
        result: 0,
        score,
        from: previous_score,
        to: next_score,
    };
    root.remove(PENDING);
    root.insert(
        "last".to_string(),
        json!({
            "battleId": battle_id, "stageId": stage_id, "day": day, "period": period,
            "runes": runes,
            "selectedScore": selection.score, "score": score,
            "hasAssist": selection.has_assist, "isPractice": is_practice,
            "completeState": complete_state, "from": previous_score, "to": next_score,
            "startedAt": required_i64(&pending, "ts")?, "finishedAt": now,
        }),
    );
    if eligible {
        update_record(&mut root, stage_id, period, score, &runes, battle_id, now)?;
    }
    // 所有拒绝分支均已完成。保留已存在的 schedule/available/rune，仅写可证分数；
    // 即使已知 rune 的 unlocked/available 位，也不能把本地 archive: 别名当作其键。
    // scores 只是本归档期最佳的镜像，切换周期后允许降低；本地按 PRTS 轮换分期，
    // 没有官服 reset 抓包，不填写无法核对的原生 schedule/available。
    if eligible {
        if previous_stage.is_none() {
            state.set_value(&stage_path, json!({ "scores": next_score, "rune": {} }))?;
        } else {
            state.set_i64(
                &[
                    "activity",
                    "TYPE_ACT5D1",
                    ACTIVITY_ID,
                    "runeStage",
                    stage_id,
                    "scores",
                ],
                next_score,
            )?;
        }
    }
    ext_set(state, &[ARCHIVE], Value::Object(root))?;
    Ok(finish)
}

fn record_best(
    root: &Map<String, Value>,
    stage_id: &str,
    period: &str,
) -> Result<Option<i64>, RuleError> {
    let Some(records) = root.get("records") else {
        return Ok(None);
    };
    let records = records
        .as_object()
        .ok_or_else(|| RuleError::internal("初代危机合约归档纪录形状非法"))?;
    let Some(stage) = records.get(stage_id) else {
        return Ok(None);
    };
    let stage = stage
        .as_object()
        .ok_or_else(|| RuleError::internal("初代危机合约归档关卡纪录形状非法"))?;
    let Some(record) = stage.get(period) else {
        return Ok(None);
    };
    record
        .get("scores")
        .and_then(Value::as_i64)
        .filter(|score| *score >= 0)
        .map(Some)
        .ok_or_else(|| RuleError::internal("初代危机合约归档最高分非法"))
}

fn update_record(
    root: &mut Map<String, Value>,
    stage_id: &str,
    period: &str,
    score: i64,
    runes: &[String],
    battle_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let best = record_best(root, stage_id, period)?;
    let records = root.entry("records").or_insert_with(|| json!({}));
    let records = records
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("初代危机合约归档纪录形状非法"))?;
    let stage = records.entry(stage_id).or_insert_with(|| json!({}));
    let stage = stage
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("初代危机合约归档关卡纪录形状非法"))?;
    if best.is_none_or(|best| score > best) {
        stage.insert(
            period.to_string(),
            json!({ "period": period, "scores": score, "runes": runes, "battleId": battle_id, "ts": now }),
        );
    }
    Ok(())
}
