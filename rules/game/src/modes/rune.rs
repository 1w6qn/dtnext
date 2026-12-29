//! 初代危机合约。原包决定开放期，显式选择历史日时只替换此活动的时钟。

use std::collections::{BTreeMap, BTreeSet};
use anyhow::{bail, Context};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use crate::ext::{ext_get, ext_set};

mod activity;
mod effects;
pub use activity::{buy_goods, buy_rune, claim, goods_list, info, refresh};

pub const ACTIVITY_ID: &str = "act5d1";
const ARCHIVE: &str = "runeArchive";
const PENDING: &str = "pending";
const LAST_BATTLE_DAY: u8 = 14;
pub const LAST_SHOP_DAY: u8 = 21;

#[derive(Debug, Clone)]
pub struct Tables {
    day: Option<u8>,
    window: Option<activity::Window>,
    native: Option<Value>,
    stages: BTreeMap<String, Stage>,
    periods: BTreeMap<String, BTreeMap<u8, String>>,
    rotations: Vec<Rotation>,
    economy: activity::Economy,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    schema_version: u8,
    activity_id: String,
    key_kind: String,
    stages: Vec<Stage>,
    rotations: Vec<Rotation>,
    challenge_sets: Vec<activity::Challenge>,
    shop: Vec<activity::Good>,
    progression: activity::Progression,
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
    level_id: String,
    name: String,
    zone: String,
    enemy_ids: Vec<String>,
    kind: StageKind,
    days: Vec<u8>,
    runes: Vec<Rune>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rotation {
    stage_id: String,
    days: Vec<u8>,
    challenge_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rune {
    id: String,
    key: String,
    label: String,
    description: String,
    score: i64,
    group: String,
    unlock_day: u8,
    days: Vec<u8>,
    assist: bool,
    #[serde(default)]
    needs_purchase: bool,
    #[serde(skip)]
    price: i64,
}

#[derive(Debug)]
struct Selection {
    score: i64,
    has_assist: bool,
}

impl Tables {
    pub fn from_custom(bytes: &[u8], day: Option<u8>) -> anyhow::Result<Self> {
        Self::from_catalog(bytes, day, "custom")
    }

    fn from_catalog(bytes: &[u8], day: Option<u8>, key_kind: &str) -> anyhow::Result<Self> {
        if day.is_some_and(|day| !(1..=LAST_SHOP_DAY).contains(&day)) {
            bail!("初代危机合约归档日必须为 1..={LAST_SHOP_DAY}");
        }
        let catalog: Catalog = dtnext_json::from_slice(bytes).context("解析初代危机合约归档目录")?;
        if catalog.schema_version != 2
            || catalog.activity_id != ACTIVITY_ID
            || catalog.key_kind != key_kind
        {
            bail!("初代合约目录须使用匹配活动、schemaVersion 2 与 keyKind={key_kind}");
        }
        let mut stages = BTreeMap::new();
        for mut stage in catalog.stages {
            if stage.stage_id.is_empty() || !valid_days(&stage.days) || stage.runes.is_empty() {
                bail!("初代危机合约归档关卡配置非法：{}", stage.stage_id);
            }
            let mut ids = BTreeSet::new();
            for rune in &mut stage.runes {
                if !rune.id.starts_with("archive:")
                    || !ids.insert(rune.id.as_str())
                    || !(0..=3).contains(&rune.score)
                    || rune.group.is_empty()
                    || !(1..=14).contains(&rune.unlock_day)
                    || !valid_days(&rune.days)
                    || rune.days.iter().any(|day| !stage.days.contains(day))
                    || rune.assist != (rune.score == 0)
                    || (rune.needs_purchase && (rune.assist || stage.kind == StageKind::Daily))
                    || effects::packed_runes(rune).is_empty()
                {
                    bail!("初代危机合约归档合约配置非法：{}", rune.id);
                }
                if rune.needs_purchase {
                    rune.price = catalog.progression.unlock_costs[(rune.score - 1) as usize];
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
        let mut daily_days = BTreeSet::new();
        for rotation in &catalog.rotations {
            let stage = stages
                .get(&rotation.stage_id)
                .filter(|stage| stage.kind == StageKind::Daily)
                .ok_or_else(|| anyhow::anyhow!("初代危机合约归档轮换关卡非法"))?;
            if !valid_days(&rotation.days) {
                bail!("初代危机合约归档轮换日期非法");
            }
            let period = rotation.days.iter().min().unwrap().to_string();
            let stage_periods = periods.entry(rotation.stage_id.clone()).or_default();
            for &day in &rotation.days {
                if !stage.days.contains(&day)
                    || !daily_days.insert(day)
                    || stage_periods.insert(day, period.clone()).is_some()
                {
                    bail!("初代危机合约归档轮换日期越界或重复");
                }
            }
        }
        if daily_days.len() != usize::from(LAST_BATTLE_DAY) {
            bail!("初代危机合约轮换未覆盖全部作战日期");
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
        let economy = activity::Economy::load(
            &stages,
            &catalog.rotations,
            catalog.challenge_sets,
            catalog.shop,
            catalog.progression,
        )?;
        Ok(Self {
            day,
            window: None,
            native: None,
            stages,
            periods,
            rotations: catalog.rotations,
            economy,
        })
    }

    pub fn day_at(&self, now: i64) -> Option<u8> {
        self.day.or_else(|| self.window?.day_at(now))
    }

    fn enabled_day(&self, now: i64) -> RuleResult<u8> {
        self.day_at(now).or_bad_request("初代危机合约不在活动或兑换期内")
    }

    fn battle_day(&self, now: i64) -> RuleResult<u8> {
        let day = self.enabled_day(now)?;
        RuleError::reject_if(
            day > LAST_BATTLE_DAY || (self.day.is_none() && self.window.is_some_and(|w| now > w.play_end)),
            "初代危机合约作战阶段已结束",
        )?;
        Ok(day)
    }

    /// 首轮第 1、2 日共用进度，常驻关整季共用进度。
    fn period(&self, day: u8, stage_id: &str) -> RuleResult<&str> {
        self.periods
            .get(stage_id)
            .and_then(|periods| periods.get(&day))
            .map(String::as_str).or_bad_request("该关卡不在初代危机合约归档当日轮换中")
    }

    fn selection(&self, day: u8, stage_id: &str, ids: &[String]) -> RuleResult<Selection> {
        let stage = self
            .stages
            .get(stage_id)
            .filter(|stage| stage.days.contains(&day))
            .or_bad_request("该关卡不在初代危机合约归档当日开放")?;
        let mut selected_ids = BTreeSet::new();
        let mut groups = BTreeSet::new();
        let mut score = 0_i64;
        let mut has_assist = false;
        for id in ids {
            RuleError::reject_if(!selected_ids.insert(id.as_str()), "不能重复选择同一归档合约")?;
            let rune = stage
                .runes
                .iter()
                .find(|rune| &rune.id == id)
                .or_bad_request("未知初代合约，须使用当前关卡的合约标识")?;
            RuleError::reject_if(day < rune.unlock_day || !rune.days.contains(&day), "所选归档合约尚未解锁或不在当日组合中")?;
            RuleError::reject_if(!groups.insert(rune.group.as_str()), "不能同时选择互斥的归档合约")?;
            score = score
                .checked_add(rune.score).or_internal("归档合约分值溢出")?;
            has_assist |= rune.assist;
        }
        // 原生风险预览在选中任一支援条款时归零，允许支援的任务仍可推进。
        Ok(Selection {
            score: if has_assist { 0 } else { score },
            has_assist,
        })
    }
}

fn valid_days(days: &[u8]) -> bool {
    !days.is_empty()
        && days.iter().all(|day| (1..=LAST_BATTLE_DAY).contains(day))
        && days.iter().copied().collect::<BTreeSet<_>>().len() == days.len()
}

pub struct StartRequest<'a> {
    pub stage_id: Option<&'a str>,
    pub runes: &'a [String],
    pub is_practice: bool,
    pub use_practice_ticket: bool,
    pub squad: &'a Value,
    pub assist_friend: &'a Value,
    pub is_replay: bool,
}

#[derive(Debug, Clone)]
pub struct Finish {
    pub result: i64,
    pub score: i64,
    pub from: i64,
    pub to: i64,
}

fn archive_root(state: &mut PlayerState) -> RuleResult<Map<String, Value>> {
    match ext_get(state, &[ARCHIVE]) {
        None => Ok(Map::new()),
        Some(Value::Object(root)) => Ok(root),
        Some(_) => Err(RuleError::internal("初代危机合约归档扩展状态损坏")),
    }
}

pub fn battle_start(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    request: StartRequest<'_>,
    battle_id: &str,
) -> RuleResult {
    let day = tables.battle_day(now)?;
    activity::check_entry(state, ACTIVITY_ID)?;
    let stage_id = request
        .stage_id
        .filter(|stage_id| !stage_id.is_empty()).or_bad_request("初代危机合约归档开局缺少 stageId")?;
    RuleError::internal_if(battle_id.is_empty(), "初代危机合约归档开局未分配 battleId")?;
    // RuneSquadHomeState.ParseRequest 固定关闭两个通用开关，免费演习另用 isPractice。
    RuleError::reject_if(request.is_replay || request.use_practice_ticket, "初代合约不开放代理或消耗演习券，演习请使用 isPractice")?;
    RuleError::reject_if(
        (!request.squad.is_object() && !request.squad.is_null())
            || (!request.assist_friend.is_object() && !request.assist_friend.is_null()),
        "初代危机合约归档编队或助战字段形状非法",
    )?;
    let selection = tables.selection(day, stage_id, request.runes)?;
    let period = tables.period(day, stage_id)?;
    let mut root = archive_root(state)?;
    activity::check_unlocked(state, tables, stage_id, request.runes)?;
    if root
        .get("last")
        .and_then(|last| last.get("battleId"))
        .and_then(Value::as_str)
        == Some(battle_id)
    {
        return Err(RuleError::bad_request("初代危机合约归档 battleId 已结算"));
    }
    let login_time = dtnext_rules_core::report::login_time_of(state);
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
    refresh(state, tables, now)
}

fn required_str<'a>(value: &'a Value, key: &str) -> RuleResult<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::internal(format!("初代危机合约归档凭证缺少 {key}")))
}

fn required_i64(value: &Value, key: &str) -> RuleResult<i64> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal(format!("初代危机合约归档凭证缺少 {key}")))
}

// 跨日结算沿用开局时的归档日。战报未通过校验时保留凭证供重试。
pub fn battle_finish(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    data: Option<&str>,
) -> RuleResult<Finish> {
    tables.enabled_day(now)?;
    let mut root = archive_root(state)?;
    let pending = root
        .remove(PENDING).filter(Value::is_object).or_bad_request("没有可结算的初代危机合约归档战斗")?;
    RuleError::reject_if(required_str(&pending, "activityId")? != ACTIVITY_ID, "初代危机合约归档战斗模式不符")?;
    let battle_id = required_str(&pending, "battleId")?;
    let stage_id = required_str(&pending, "stageId")?;
    let day = u8::try_from(required_i64(&pending, "day")?)
        .ok()
        .filter(|day| (1..=LAST_BATTLE_DAY).contains(day)).or_internal("初代危机合约归档凭证日期非法")?;
    let runes = Vec::<String>::deserialize(
        pending.get("runes").or_internal("初代危机合约归档凭证缺少 runes")?,
    )
    .map_err(|_| RuleError::internal("初代危机合约归档凭证 runes 形状非法"))?;
    let selection = tables.selection(day, stage_id, &runes)?;
    let period = tables.period(day, stage_id)?;
    if required_str(&pending, "period")? != period
        || required_i64(&pending, "score")? != selection.score
        || pending.field_bool("hasAssist") != Some(selection.has_assist)
    {
        return Err(RuleError::internal("初代危机合约归档凭证与目录不一致"));
    }
    let is_practice = pending
        .field_bool("isPractice").or_internal("初代危机合约归档凭证缺少 isPractice")?;
    let login_time = required_i64(&pending, "loginTime")?;
    let payload = data
        .filter(|payload| !payload.is_empty()).or_bad_request("初代危机合约归档结算缺少加密 data")?;
    let report = dtnext_rules_core::report::decrypt_battle_data(payload, login_time)
        .map_err(|_| RuleError::bad_request("初代危机合约归档战报解密失败"))?;
    RuleError::reject_if(report.field_str("battleId") != Some(battle_id), "初代危机合约归档 battleId 不符")?;
    let complete_state = report.field_i64("completeState")
        .filter(|rank| (1..=3).contains(rank)).or_bad_request("初代危机合约归档 completeState 非法")?;
    // 归档沿用三星结算门槛，尝试和通关作为独立任务进度。
    let passed = complete_state == 3;
    let score = if passed { selection.score } else { 0 };
    let eligible = passed && !is_practice && !selection.has_assist;
    let previous_score = record_best(&root, stage_id, period)?.unwrap_or(0);
    let next_score = if eligible {
        previous_score.max(score)
    } else {
        previous_score
    };
    let finish = Finish {
        result: 0,
        score,
        from: previous_score,
        to: next_score,
    };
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
    if !is_practice {
        activity::advance_battle(
            state,
            tables,
            activity::BattleProgress {
                day,
                stage_id,
                runes: &runes,
                complete_state,
                score: if eligible { Some(score) } else { None },
                has_assist: selection.has_assist,
            },
        )?;
    }
    ext_set(state, &[ARCHIVE], Value::Object(root))?;
    refresh(state, tables, now)?;
    Ok(finish)
}

fn record_best(root: &Map<String, Value>, stage_id: &str, period: &str) -> RuleResult<Option<i64>> {
    let records = some_or!(root.get("records"), return Ok(None));
    let records = records.as_object().or_internal("初代危机合约归档纪录形状非法")?;
    let stage = some_or!(records.get(stage_id), return Ok(None));
    let stage = stage.as_object().or_internal("初代危机合约归档关卡纪录形状非法")?;
    let record = some_or!(stage.get(period), return Ok(None));
    record.field_i64("scores")
        .filter(|score| *score >= 0).map(Some).or_internal("初代危机合约归档最高分非法")
}

fn update_record(
    root: &mut Map<String, Value>,
    stage_id: &str,
    period: &str,
    score: i64,
    runes: &[String],
    battle_id: &str,
    now: i64,
) -> RuleResult {
    let best = record_best(root, stage_id, period)?;
    let records = root.entry("records").or_insert_with(|| json!({}));
    let records = records.as_object_mut().or_internal("初代危机合约归档纪录形状非法")?;
    let stage = records.entry(stage_id).or_insert_with(|| json!({}));
    let stage = stage.as_object_mut().or_internal("初代危机合约归档关卡纪录形状非法")?;
    if best.is_none_or(|best| score > best) {
        stage.insert(
            period.to_string(),
            json!({ "period": period, "scores": score, "runes": runes, "battleId": battle_id, "ts": now }),
        );
    }
    Ok(())
}
