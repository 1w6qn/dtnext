//! /recalRune/* —— 重构符文（危机合约的第三族赛季玩法）3 端点。
//!
//! 静态数据来自内容包 crisis_v2_table.clz_Torappu_CrisisV2SharedData.RecalRuneData：
//! 2 个赛季、每季 4 关、逐关符文分值、奖章门槛与赛季奖励（ItemBundle），无外置 JSON。
//! 玩家存档分区 recalRune.seasons[seasonId] 与客户端 PlayerRecalRune 同形：
//! - stage[stageId] = { state, record, runes }（state 0=未通关 / 1=通关，record=最高分）；
//! - reward = { junior, senior }（已领为 1）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/crisis/crisis-recalrune.ts：
//! - 战斗上下文：battleStart 把 {seasonId,stageId,runes} 存进 recalRune.pendingBattle
//!   （DN 扩展键，客户端忽略），battleFinish 消费后删除；重复 finish 回 400。
//! - 计分：所选符文在该关 Runes[runeId].score 之和（表里没有的符文按 0）。
//! - 解密失败或 data 为空时按通关处理（completeState=3），对齐参考实现。
//! - 通关态不可逆、record 单调不减（同分不算新纪录），runes 记录取得该 record 那次作战；
//!   未通关仍会建出关卡条目（state=0/record=0），对齐参考实现。
//! - 赛季奖励：已获该档奖章数（record >= 关卡奖章分）>= ConstData 门槛才可领，
//!   领取态写 1，奖励经 grant_rewards 入账（FURN / HOME_BACKGROUND）。

use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::item::ITEM_TYPE_ENUM;
use crate::RuleError;

/// 重构符文数据所在表（与 crisis V2 共享表同根）。
pub const CRISIS_V2_TABLE: &str = "crisis_v2_table";
/// 共享表根类。
pub const CRISIS_V2_CLASS: &str = "clz_Torappu_CrisisV2SharedData";
/// 共享表里的重构符文段。
pub const RECAL_RUNE_FIELD: &str = "RecalRuneData";
/// 玩家存档分区。
pub const ROOT: &str = "recalRune";
/// 战斗上下文键（存档内附加键，客户端忽略）。
pub const PENDING_BATTLE: &str = "pendingBattle";
/// 客户端 completeState 的成功值（CS State.PASSED）。
const COMPLETE_STATE_PASSED: i64 = 3;

// ---------------------------------------------------------------------------
// 静态表
// ---------------------------------------------------------------------------

/// 一个重构符文关卡。
#[derive(Debug, Clone)]
pub struct RecalStage {
    pub stage_id: String,
    /// junior 档奖章分（表内缺省按 0）。
    pub junior_medal_score: i64,
    /// senior 档奖章分（表内缺省按 0）。
    pub senior_medal_score: i64,
    /// 符文 id → 分值（FlatBuffers 省略默认值 0 的项）。
    runes: BTreeMap<String, i64>,
}

impl RecalStage {
    /// 符文在该关的分值；表里没有该符文时返回 None（调用方按 0 计）。
    pub fn score(&self, rune_id: &str) -> Option<i64> {
        self.runes.get(rune_id).copied()
    }

    /// 该关登记的符文条数（诊断用）。
    pub fn rune_count(&self) -> usize {
        self.runes.len()
    }
}

/// 一个重构符文赛季。
#[derive(Debug, Clone)]
pub struct RecalSeason {
    pub season_id: String,
    /// 赛季开始时间（秒，UNIX）。
    pub start_ts: i64,
    junior_reward: Option<RewardBundle>,
    senior_reward: Option<RewardBundle>,
    stages: BTreeMap<String, RecalStage>,
}

impl RecalSeason {
    pub fn stage(&self, stage_id: &str) -> Option<&RecalStage> {
        self.stages.get(stage_id)
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    /// 该档位奖励（表内缺项时 None）。
    pub fn reward(&self, senior: bool) -> Option<&RewardBundle> {
        if senior {
            self.senior_reward.as_ref()
        } else {
            self.junior_reward.as_ref()
        }
    }

    /// 逐关迭代（奖章计数用）。
    pub fn stages(&self) -> impl Iterator<Item = (&str, &RecalStage)> {
        self.stages.iter().map(|(id, stage)| (id.as_str(), stage))
    }
}

/// 重构符文静态表（缺内容包时为空表，端点一律 fail-closed）。
#[derive(Debug, Clone, Default)]
pub struct RecalRuneTables {
    seasons: BTreeMap<String, RecalSeason>,
    junior_reward_medals: i64,
    senior_reward_medals: i64,
}

impl RecalRuneTables {
    /// 从内容包加载（缺表/缺段时返回空表）。
    pub fn load(package: &Package) -> Self {
        let mut tables = Self::default();
        let Some(root) = package.root_record(CRISIS_V2_TABLE, CRISIS_V2_CLASS) else {
            return tables;
        };
        let Some(shared) = root.table(RECAL_RUNE_FIELD) else {
            return tables;
        };
        if let Some(consts) = shared.table("ConstData") {
            tables.junior_reward_medals = consts.i64("JuniorRewardMedalCount").unwrap_or(0);
            tables.senior_reward_medals = consts.i64("SeniorRewardMedalCount").unwrap_or(0);
        }
        for (_, season) in dict_entries(&shared, "Seasons") {
            let season_id = season.str("SeasonId").unwrap_or("").to_string();
            if season_id.is_empty() {
                continue;
            }
            let mut stages = BTreeMap::new();
            for (_, stage) in dict_entries(&season, "Stages") {
                let stage_id = stage.str("StageId").unwrap_or("").to_string();
                if stage_id.is_empty() {
                    continue;
                }
                let mut runes = BTreeMap::new();
                for (_, rune) in dict_entries(&stage, "Runes") {
                    let rune_id = rune.str("RuneId").unwrap_or("").to_string();
                    if rune_id.is_empty() {
                        continue;
                    }
                    runes.insert(rune_id, rune.i64("Score").unwrap_or(0));
                }
                stages.insert(
                    stage_id.clone(),
                    RecalStage {
                        stage_id,
                        junior_medal_score: stage.i64("JuniorMedalScore").unwrap_or(0),
                        senior_medal_score: stage.i64("SeniorMedalScore").unwrap_or(0),
                        runes,
                    },
                );
            }
            tables.seasons.insert(
                season_id.clone(),
                RecalSeason {
                    season_id,
                    start_ts: season.i64("StartTs").unwrap_or(0),
                    junior_reward: reward_bundle(&season, "JuniorReward", package),
                    senior_reward: reward_bundle(&season, "SeniorReward", package),
                    stages,
                },
            );
        }
        tables
    }

    pub fn season_count(&self) -> usize {
        self.seasons.len()
    }

    pub fn season(&self, season_id: &str) -> Option<&RecalSeason> {
        self.seasons.get(season_id)
    }

    pub fn junior_reward_medals(&self) -> i64 {
        self.junior_reward_medals
    }

    pub fn senior_reward_medals(&self) -> i64 {
        self.senior_reward_medals
    }
}

/// FlatBuffers dict（[{Key,Value}] 列表）逐条展开。
fn dict_entries<'a>(record: &Record<'a>, field: &str) -> Vec<(String, Record<'a>)> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let key = entry.str("Key").unwrap_or("").to_string();
        let Some(value) = entry.table("Value") else {
            continue;
        };
        out.push((key, value));
    }
    out
}

/// 读一条 ItemBundle 奖励（缺 id / count 非正时 None）。
fn reward_bundle(record: &Record<'_>, field: &str, package: &Package) -> Option<RewardBundle> {
    let item = record.table(field)?;
    let id = item.str("Id").unwrap_or("").to_string();
    let count = item.i64("Count").unwrap_or(0);
    if id.is_empty() || count <= 0 {
        return None;
    }
    let item_type = item
        .i64("Type")
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
        .unwrap_or("ITEM")
        .to_string();
    Some(RewardBundle::new(id, count, item_type))
}

// ---------------------------------------------------------------------------
// 存档分区
// ---------------------------------------------------------------------------

fn read_root(state: &mut PlayerState) -> Value {
    match state.get(&[ROOT]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    }
}

fn store_root(state: &mut PlayerState, root: &Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&[ROOT], root.clone())?)
}

fn ensure_obj_child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Value {
    if !parent.is_object() {
        *parent = json!({});
    }
    let map = parent.as_object_mut().expect("object");
    let needs = !map.get(key).map(Value::is_object).unwrap_or(false);
    if needs {
        map.insert(key.to_string(), json!({}));
    }
    map.get_mut(key).expect("child")
}

/// 取（必要时创建）某赛季某关的存档条目。
fn ensure_stage_entry<
    'a,
>(
    root: &'a mut Value,
    season_id: &str,
    stage_id: &str,
) -> &'a mut Value {
    let seasons = ensure_obj_child(root, "seasons");
    let season = ensure_obj_child(seasons, season_id);
    let stage_map = ensure_obj_child(season, "stage");
    let map = stage_map.as_object_mut().expect("stage map");
    map.entry(stage_id.to_string())
        .or_insert_with(|| json!({ "state": 0, "record": 0, "runes": [] }))
}

fn num_i64(value: Option<&Value>) -> i64 {
    value
        .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|v| v as i64)))
        .unwrap_or(0)
}

fn reward_claimed(root: &Value, season_id: &str, key: &str) -> bool {
    root.get("seasons")
        .and_then(|value| value.get(season_id))
        .and_then(|value| value.get("reward"))
        .and_then(|value| value.get(key))
        .and_then(Value::as_i64)
        == Some(1)
}

/// 战斗上下文（battleStart 写入的 seasonId/stageId/runes）。
fn pending_context(root: &Value) -> Result<(String, String, Vec<String>), RuleError> {
    let missing = || RuleError::bad_request("重构符文战斗上下文缺失或赛季/关卡不在数据表中");
    let Some(pending) = root.get(PENDING_BATTLE).filter(|value| value.is_object()) else {
        return Err(missing());
    };
    let season_id = pending.get("seasonId").and_then(Value::as_str).unwrap_or("").to_string();
    let stage_id = pending.get("stageId").and_then(Value::as_str).unwrap_or("").to_string();
    if season_id.is_empty() || stage_id.is_empty() {
        return Err(missing());
    }
    let runes = pending
        .get("runes")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok((season_id, stage_id, runes))
}

// ---------------------------------------------------------------------------
// 端点
// ---------------------------------------------------------------------------

/// /recalRune/battleStart 结果（响应额外字段只有 result/battleId，固定值由调用方给）。
pub struct RecalBattleStart;

/// /recalRune/battleFinish 的结算结果。
#[derive(Debug, Clone)]
pub struct RecalBattleFinish {
    pub season_id: String,
    pub stage_id: String,
    /// 1 = 通关，0 = 未通关。
    pub state: i64,
    /// 本次得分（所选符文分值之和）。
    pub score: i64,
    /// 本次是否刷新该关最高分（同分不算）。
    pub new_record: bool,
    /// 本次作战所选符文。
    pub runes: Vec<String>,
    /// 剩余生命值（解密失败为 0）。
    pub hp: i64,
    pub ts: i64,
}

/// /recalRune/gainSeasonReward 的结果。
#[derive(Debug, Clone, Default)]
pub struct RecalSeasonReward {
    /// 本次实际发放的物品（已领时为空）。
    pub items: Vec<crate::GrantedItem>,
    /// 是否已处于领取态（含本次领取）。
    pub claimed: bool,
    /// 分区是否真的写入了领取标记。
    pub changed: bool,
}

/// 空串在错误消息里显示为 (空)。
fn label(id: &str) -> &str {
    if id.is_empty() {
        "(空)"
    } else {
        id
    }
}

/// /recalRune/battleStart —— 校验赛季/关卡后记录战斗上下文。
pub fn battle_start(
    state: &mut PlayerState,
    tables: &RecalRuneTables,
    season_id: &str,
    stage_id: &str,
    runes: &[String],
    now: i64,
) -> Result<(), RuleError> {
    let season_id = season_id.trim();
    let stage_id = stage_id.trim();
    let season = tables
        .season(season_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文赛季：{}", label(season_id))))?;
    if season.stage(stage_id).is_none() {
        return Err(RuleError::bad_request(format!(
            "未知重构符文关卡：{}",
            label(stage_id)
        )));
    }
    write_pending(state, season_id, stage_id, runes, now)
}

/// WAL 重放：只恢复战斗上下文（不再校验静态表，live 请求已校验过）。
pub fn battle_start_replay(
    state: &mut PlayerState,
    now: i64,
    season_id: &str,
    stage_id: &str,
    runes: &[String],
) -> Result<(), RuleError> {
    write_pending(state, season_id, stage_id, runes, now)
}

fn write_pending(
    state: &mut PlayerState,
    season_id: &str,
    stage_id: &str,
    runes: &[String],
    now: i64,
) -> Result<(), RuleError> {
    let mut root = read_root(state);
    if !root.is_object() {
        root = json!({});
    }
    root.as_object_mut()
        .expect("recalRune root is an object")
        .insert(
            PENDING_BATTLE.to_string(),
            json!({
                "seasonId": season_id,
                "stageId": stage_id,
                "runes": runes,
                "ts": now,
            }),
        );
    store_root(state, &root)?;
    Ok(())
}

/// /recalRune/battleFinish —— 计分 + 通关态/最高分落盘（消费战斗上下文）。
pub fn battle_finish(
    state: &mut PlayerState,
    tables: &RecalRuneTables,
    login_time: i64,
    data: Option<&str>,
    now: i64,
) -> Result<RecalBattleFinish, RuleError> {
    let root = read_root(state);
    let (season_id, stage_id, runes) = pending_context(&root)?;
    let season = tables
        .season(&season_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文赛季：{season_id}")))?;
    let stage = season
        .stage(&stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文关卡：{stage_id}")))?;
    let score: i64 = runes
        .iter()
        .map(|rune_id| stage.score(rune_id).unwrap_or(0))
        .sum();
    let (completed, hp) = match data.map(str::trim).filter(|data| !data.is_empty()) {
        Some(payload) => match crate::tower::decrypt_battle_data(payload, login_time) {
            Ok(value) => {
                let complete_state = num_i64(value.get("completeState"));
                let hp = num_i64(
                    value
                        .get("battleData")
                        .and_then(|value| value.get("stats"))
                        .and_then(|value| value.get("leftHp")),
                );
                (complete_state == COMPLETE_STATE_PASSED, hp)
            }
            Err(()) => (true, 0),
        },
        None => (true, 0),
    };
    apply_finish(state, now, &season_id, &stage_id, completed, score, &runes, hp)
}

/// WAL 重放：直接按记录结论落档，不再解密。
#[allow(clippy::too_many_arguments)]
pub fn battle_finish_replay(
    state: &mut PlayerState,
    now: i64,
    season_id: &str,
    stage_id: &str,
    completed: bool,
    score: i64,
    runes: &[String],
    hp: i64,
) -> Result<RecalBattleFinish, RuleError> {
    apply_finish(state, now, season_id, stage_id, completed, score, runes, hp)
}

#[allow(clippy::too_many_arguments)]
fn apply_finish(
    state: &mut PlayerState,
    now: i64,
    season_id: &str,
    stage_id: &str,
    completed: bool,
    score: i64,
    runes: &[String],
    hp: i64,
) -> Result<RecalBattleFinish, RuleError> {
    let mut root = read_root(state);
    if let Some(map) = root.as_object_mut() {
        map.remove(PENDING_BATTLE);
    }
    let state_value = if completed { 1 } else { 0 };
    let mut new_record = false;
    let entry = ensure_stage_entry(&mut root, season_id, stage_id);
    if completed {
        let old_record = entry.get("record").and_then(Value::as_i64).unwrap_or(0);
        entry["state"] = json!(1);
        if score > old_record {
            entry["record"] = json!(score);
            entry["runes"] = json!(runes);
            new_record = true;
        }
    }
    store_root(state, &root)?;
    Ok(RecalBattleFinish {
        season_id: season_id.to_string(),
        stage_id: stage_id.to_string(),
        state: state_value,
        score,
        new_record,
        runes: runes.to_vec(),
        hp,
        ts: now,
    })
}

/// /recalRune/gainSeasonReward —— 奖章门槛判定 + 领取态落盘 + 奖励入账。
pub fn gain_season_reward(
    state: &mut PlayerState,
    tables: &RecalRuneTables,
    package: Option<&Package>,
    now: i64,
    season_id: &str,
    reward_type: i64,
) -> Result<RecalSeasonReward, RuleError> {
    let season_id = season_id.trim();
    let senior = match reward_type {
        0 => false,
        1 => true,
        other => {
            return Err(RuleError::bad_request(format!(
                "非法的重构符文奖励档位：{other}"
            )));
        }
    };
    let season = tables.season(season_id).ok_or_else(|| {
        RuleError::bad_request(format!("重构符文赛季不存在: {}", label(season_id)))
    })?;
    let key = if senior { "senior" } else { "junior" };
    let need = if senior {
        tables.senior_reward_medals
    } else {
        tables.junior_reward_medals
    };
    let mut root = read_root(state);
    if reward_claimed(&root, season_id, key) {
        return Ok(RecalSeasonReward {
            items: Vec::new(),
            claimed: true,
            changed: false,
        });
    }
    let mut earned = 0i64;
    for (stage_id, stage) in season.stages() {
        let record = root
            .get("seasons")
            .and_then(|value| value.get(season_id))
            .and_then(|value| value.get("stage"))
            .and_then(|value| value.get(stage_id))
            .and_then(|value| value.get("record"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let threshold = if senior {
            stage.senior_medal_score
        } else {
            stage.junior_medal_score
        };
        if record >= threshold {
            earned += 1;
        }
    }
    if earned < need {
        return Err(RuleError::bad_request(format!(
            "重构符文赛季奖励未达成：已获 {earned} / 需 {need} 枚奖章"
        )));
    }
    let Some(reward) = season.reward(senior).cloned() else {
        return Err(RuleError::internal("重构符文赛季奖励配置缺失"));
    };
    let seasons = ensure_obj_child(&mut root, "seasons");
    let season_value = ensure_obj_child(seasons, season_id);
    let reward_value = ensure_obj_child(season_value, "reward");
    reward_value[key] = json!(1);
    let changed = store_root(state, &root)?;
    let items = grant_rewards(state, package, now, &[reward])?;
    Ok(RecalSeasonReward {
        items,
        claimed: true,
        changed,
    })
}

/// WAL 重放：按记录直接写领取标记并补发记录里的物品（不再查静态表）。
pub fn gain_season_reward_replay(
    state: &mut PlayerState,
    now: i64,
    season_id: &str,
    senior: bool,
    items: &[RewardBundle],
) -> Result<bool, RuleError> {
    let key = if senior { "senior" } else { "junior" };
    let mut root = read_root(state);
    if reward_claimed(&root, season_id, key) {
        return Ok(false);
    }
    let seasons = ensure_obj_child(&mut root, "seasons");
    let season_value = ensure_obj_child(seasons, season_id);
    let reward_value = ensure_obj_child(season_value, "reward");
    reward_value[key] = json!(1);
    let changed = store_root(state, &root)?;
    let _ = grant_rewards(state, None, now, items)?;
    Ok(changed)
}
