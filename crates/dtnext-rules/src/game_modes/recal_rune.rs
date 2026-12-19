//! 全息作战矩阵（/recalRune/*）。
//!
//! 解锁关卡、指标分组与报酬来自 RecalRuneData；已核实的历史公开开放时间由规则数据补充。
//! 基础指标必须生效且不计分，批次开放后常驻：<https://prts.wiki/w/全息作战矩阵>。

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_rules_core::reward::{ITEM_TYPE_ENUM, RewardBundle};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_confirmed_bundle;
use crate::RuleError;

/// 重构符文数据所在表（与 crisis V2 共享表同根）。
pub const CRISIS_V2_TABLE: &str = "crisis_v2_table";
pub const CRISIS_V2_CLASS: &str = "clz_Torappu_CrisisV2SharedData";
pub const RECAL_RUNE_FIELD: &str = "RecalRuneData";
pub const ROOT: &str = "recalRune";
pub const PENDING_BATTLE: &str = "pending";
/// 客户端 completeState 的成功值（CS State.PASSED）。
const COMPLETE_STATE_PASSED: i64 = 3;

const PUBLIC_OPENING_RULE: &str = "recal-rune-public-opening";
const PUBLIC_OPENING_BUNDLED: &[u8] =
    include_bytes!("../../../../data/rule-data/recal-rune-public-opening.json");

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublicOpeningFloor {
    content_hashes: Vec<String>,
    season_id: String,
    resource_start_ts: i64,
    public_open_ts: i64,
    sources: Vec<String>,
}

impl PublicOpeningFloor {
    fn applies_to(&self, package: &Package) -> bool {
        !self.season_id.is_empty()
            && self.resource_start_ts > 0
            && self.public_open_ts >= self.resource_start_ts
            && self.sources.iter().any(|source| !source.trim().is_empty())
            && self.content_hashes.iter().any(|hash| hash == &package.content_hash)
    }

    fn load(package: &Package) -> Option<Self> {
        let mut bundled =
            dtnext_json::from_slice::<Self>(PUBLIC_OPENING_BUNDLED).ok()?;
        if !bundled.applies_to(package) {
            return None;
        }
        if let Some(bytes) = package.rule_data(PUBLIC_OPENING_RULE) {
            match dtnext_json::from_slice::<Self>(bytes) {
                Ok(policy) if policy.applies_to(package)
                    && policy.season_id == bundled.season_id
                    && policy.resource_start_ts == bundled.resource_start_ts
                    && policy.public_open_ts >= bundled.public_open_ts =>
                {
                    bundled.public_open_ts = policy.public_open_ts;
                }
                _ => tracing::warn!("全息作战矩阵公开开放配置未匹配已核实批次，保留内置规则"),
            }
        }
        Some(bundled)
    }

    fn effective_start(&self, season_id: &str, resource_start_ts: i64) -> i64 {
        if self.season_id == season_id && self.resource_start_ts == resource_start_ts {
            resource_start_ts.max(self.public_open_ts)
        } else {
            resource_start_ts
        }
    }
}

// 静态表

#[derive(Debug, Clone)]
pub struct RecalStage {
    pub stage_id: String,
    /// junior 档奖章分（表内缺省按 0）。
    pub junior_medal_score: i64,
    /// senior 档奖章分（表内缺省按 0）。
    pub senior_medal_score: i64,
    runes: BTreeMap<String, RecalRune>,
}

#[derive(Debug, Clone)]
struct RecalRune {
    score: i64,
    essential: bool,
    group: Option<String>,
}

impl RecalStage {
    fn selection(&self, runes: &[String]) -> Result<(Vec<String>, i64), RuleError> {
        let mut selected = BTreeSet::new();
        let mut groups = BTreeSet::new();
        let mut essential_groups = BTreeSet::new();
        let mut score = 0i64;
        for id in runes {
            let rune = self.runes.get(id).ok_or_else(|| {
                RuleError::bad_request(format!("全息作战矩阵指标不属于当前关卡：{id}"))
            })?;
            if !selected.insert(id.as_str()) {
                return Err(RuleError::bad_request("全息作战矩阵指标重复"));
            }
            if let Some(group) = rune.group.as_deref() {
                if !groups.insert(group) {
                    return Err(RuleError::bad_request("全息作战矩阵指标互斥"));
                }
                if rune.essential {
                    essential_groups.insert(group);
                }
            }
            if !rune.essential {
                score = score.saturating_add(rune.score);
            }
        }

        let mut normalized = runes.to_vec();
        for (id, rune) in self.runes.iter().filter(|(_, rune)| rune.essential) {
            if let Some(group) = rune.group.as_deref() {
                if !essential_groups.contains(group) {
                    return Err(RuleError::bad_request("全息作战矩阵缺少基础组指标"));
                }
            } else if !selected.contains(id.as_str()) {
                // 固定指标不是可选项；即使请求未单列它，也保留在结算记录中。
                normalized.push(id.clone());
            }
        }
        Ok((normalized, score))
    }

    pub(crate) fn maximum_valid_score(&self) -> Result<i64, RuleError> {
        let mut selected = Vec::new();
        let mut groups = BTreeMap::<&str, (&str, &RecalRune)>::new();
        for (id, rune) in &self.runes {
            if let Some(group) = rune.group.as_deref() {
                let prefer = groups.get(group).is_none_or(|(_, current)| {
                    (rune.essential, rune.score) > (current.essential, current.score)
                });
                if prefer {
                    groups.insert(group, (id, rune));
                }
            } else if rune.essential || rune.score > 0 {
                selected.push(id.clone());
            }
        }
        for (id, rune) in groups.into_values() {
            if rune.essential || rune.score > 0 {
                selected.push(id.to_owned());
            }
        }
        self.selection(&selected).map(|(_, score)| score)
    }

    /// 该关登记的符文条数（诊断用）。
    pub fn rune_count(&self) -> usize {
        self.runes.len()
    }
}

#[derive(Debug, Clone)]
pub struct RecalSeason {
    pub season_id: String,
    /// 服务端有效开放时间（秒，UNIX）；不改客户端资源。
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
    unlock_level_ids: Vec<String>,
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
            if let Some(levels) = consts.list("UnlockLevelIds") {
                tables.unlock_level_ids = dtnext_data::record::strings(Some(levels))
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
        }
        let opening = PublicOpeningFloor::load(package);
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
                    runes.insert(
                        rune_id,
                        RecalRune {
                            score: rune.i64("Score").unwrap_or(0),
                            essential: rune.bool("Essential").unwrap_or(false),
                            group: rune
                                .str("ExclusiveGroupId")
                                .filter(|id| !id.is_empty())
                                .map(str::to_owned),
                        },
                    );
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
            let resource_start_ts = season.i64("StartTs").unwrap_or(0);
            let start_ts = opening.as_ref().map_or(resource_start_ts, |policy| {
                policy.effective_start(&season_id, resource_start_ts)
            });
            tables.seasons.insert(
                season_id.clone(),
                RecalSeason {
                    season_id,
                    start_ts,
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

    fn playable_season(
        &self,
        state: &mut PlayerState,
        season_id: &str,
        now: i64,
    ) -> Result<&RecalSeason, RuleError> {
        let season = self
            .season(season_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知重构符文批次：{season_id}")))?;
        if now < season.start_ts {
            return Err(RuleError::bad_request("全息作战矩阵批次尚未开放"));
        }
        if !self.unlock_level_ids.iter().any(|id| {
            state
                .get_i64(&["dungeon", "stages", id, "state"])
                .unwrap_or_default()
                >= 2
        }) {
            return Err(RuleError::bad_request("尚未通关全息作战矩阵的解锁关卡"));
        }
        Ok(season)
    }

    pub(crate) fn playable_seasons(
        &self,
        state: &mut PlayerState,
        now: i64,
    ) -> Vec<&RecalSeason> {
        self.seasons
            .values()
            .filter(|season| self.playable_season(state, &season.season_id, now).is_ok())
            .collect()
    }

    pub fn junior_reward_medals(&self) -> i64 {
        self.junior_reward_medals
    }

    pub fn senior_reward_medals(&self) -> i64 {
        self.senior_reward_medals
    }

    pub(crate) fn next_opening(&self, now: i64) -> i64 {
        self.seasons.values().map(|season| season.start_ts)
            .filter(|&start| start > now).min().unwrap_or(i64::MAX)
    }

    /// 客户端需要玩家分区和关卡条目才能显示全息作战矩阵批次。
    pub fn sync_progress(&self, state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
        let mut seasons = self
            .seasons
            .values()
            .filter(|season| season.start_ts <= now && !season.stages.is_empty())
            .peekable();
        if seasons.peek().is_none() {
            return Ok(());
        }
        let mut root = read_root(state);
        for season in seasons {
            for stage_id in season.stages.keys() {
                ensure_stage_entry(&mut root, &season.season_id, stage_id);
            }
            let entries = ensure_obj_child(&mut root, "seasons");
            let entry = ensure_obj_child(entries, &season.season_id);
            let reward = ensure_obj_child(entry, "reward")
                .as_object_mut()
                .expect("reward object");
            for key in ["junior", "senior"] {
                reward.entry(key).or_insert(json!(0));
            }
        }
        store_root(state, &root)?;
        Ok(())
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

// 存档分区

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

fn ensure_stage_entry<'a>(root: &'a mut Value, season_id: &str, stage_id: &str) -> &'a mut Value {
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

/// 战斗上下文（battleStart 写入的 seasonId/stageId/runes，落在 `dnExt.recalRune.pending`）。
fn pending_context(state: &mut PlayerState) -> Result<(String, String, Vec<String>), RuleError> {
    let missing = || RuleError::bad_request("重构符文战斗上下文缺失或赛季/关卡不在数据表中");
    let Some(pending) =
        ext_get(state, &["recalRune", PENDING_BATTLE]).filter(|value| value.is_object())
    else {
        return Err(missing());
    };
    let season_id = pending
        .get("seasonId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let stage_id = pending
        .get("stageId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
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

// 端点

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
    pub runes: Vec<String>,
    /// 剩余生命值（解密失败为 0）。
    pub hp: i64,
    pub ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RecalSeasonReward {
    /// 本次实际发放的物品（已领时为空）。
    pub items: Vec<crate::GrantedItem>,
    /// 是否已处于领取态（含本次领取）。
    pub claimed: bool,
    /// 分区是否真的写入了领取标记。
    pub changed: bool,
}

fn label(id: &str) -> &str {
    if id.is_empty() {
        "(空)"
    } else {
        id
    }
}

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
    let season = tables.playable_season(state, season_id, now)?;
    let stage = season
        .stage(stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文关卡：{}", label(stage_id))))?;
    let (runes, _) = stage.selection(runes)?;
    write_pending(state, season_id, stage_id, &runes, now)
}

fn write_pending(
    state: &mut PlayerState,
    season_id: &str,
    stage_id: &str,
    runes: &[String],
    now: i64,
) -> Result<(), RuleError> {
    ext_set(
        state,
        &["recalRune", PENDING_BATTLE],
        json!({
            "seasonId": season_id,
            "stageId": stage_id,
            "runes": runes,
            "ts": now,
        }),
    )?;
    Ok(())
}

pub fn battle_finish(
    state: &mut PlayerState,
    tables: &RecalRuneTables,
    package: Option<&Package>,
    login_time: i64,
    data: Option<&str>,
    now: i64,
) -> Result<RecalBattleFinish, RuleError> {
    let (season_id, stage_id, runes) = pending_context(state)?;
    let season = tables
        .season(&season_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文赛季：{season_id}")))?;
    let stage = season
        .stage(&stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文关卡：{stage_id}")))?;
    let (runes, score) = stage.selection(&runes)?;
    // 战报缺失或解密失败时保留上下文供重试。仅 PASSED(3) 算通关。
    let payload = data
        .map(str::trim)
        .filter(|payload| !payload.is_empty())
        .ok_or_else(|| RuleError::bad_request("战斗数据缺失：重建符文结算需要 data"))?;
    let value = dtnext_rules_core::report::decrypt_battle_data(payload, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))?;
    let complete_state = num_i64(value.get("completeState"));
    let hp = num_i64(
        value
            .get("battleData")
            .and_then(|value| value.get("stats"))
            .and_then(|value| value.get("leftHp")),
    );
    let (completed, hp) = (complete_state == COMPLETE_STATE_PASSED, hp);
    let outcome = apply_finish(
        state, now, &season_id, &stage_id, completed, score, &runes, hp,
    )?;
    if let Some(package) = package.filter(|_| outcome.new_record) {
        crate::medal_progress::settle_recal_rune_stage_medals(
            state, package, now, &season_id, &stage_id,
        )?;
    }
    Ok(outcome)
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
    let _ = ext_remove(state, &["recalRune", PENDING_BATTLE]);
    let state_value = if completed { 1 } else { 0 };
    let mut new_record = false;
    let entry = ensure_stage_entry(&mut root, season_id, stage_id);
    if completed {
        let old_record = entry.get("record").and_then(Value::as_i64).unwrap_or(0);
        entry["state"] = json!(1);
        if score > old_record {
            entry["record"] = json!(score);
            new_record = true;
        }
        // 存档累计历史 passedRunes，响应只返回本次选择。
        let passed = &mut entry["runes"];
        if !passed.is_array() {
            *passed = json!([]);
        }
        let passed = passed.as_array_mut().expect("passed runes array");
        for rune in runes {
            if !passed.iter().any(|id| id.as_str() == Some(rune.as_str())) {
                passed.push(json!(rune));
            }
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

fn earned_season_medals(root: &Value, season: &RecalSeason, senior: bool) -> i64 {
    let mut earned = 0i64;
    for (stage_id, stage) in season.stages() {
        let entry = &root["seasons"][&season.season_id]["stage"][stage_id];
        let record = entry.get("record").and_then(Value::as_i64).unwrap_or(0);
        let threshold = if senior {
            stage.senior_medal_score
        } else {
            stage.junior_medal_score
        };
        if threshold > 0 && entry["state"].as_i64() == Some(1) && record >= threshold {
            earned += 1;
        }
    }
    earned
}

/// Claim only actually earned current season tiers. No match, score or unlock
/// state is created by this operation.
pub(crate) fn settle_earned_season_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let tables = RecalRuneTables::load(package);
    let root = read_root(state);
    let mut staged = state.fork();
    let mut claims = 0;
    for season in tables.playable_seasons(&mut staged, now) {
        for (tier, senior, need) in [
            (0, false, tables.junior_reward_medals()),
            (1, true, tables.senior_reward_medals()),
        ] {
            if need <= 0 || season.reward(senior).is_none()
                || earned_season_medals(&root, season, senior) < need
            {
                continue;
            }
            let outcome = gain_season_reward(
                &mut staged, &tables, Some(package), now, &season.season_id, tier,
            )?;
            claims += usize::from(outcome.changed);
        }
    }
    *state = staged;
    Ok(claims)
}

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
    let season = tables.playable_season(state, season_id, now)?;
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
    let earned = earned_season_medals(&root, season, senior);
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
    let mut draft = state.fork();
    let items = grant_confirmed_bundle(&mut draft, package, now, &reward)?
        .ok_or_else(|| RuleError::internal("全息作战赛季奖励未能入库"))?;
    let changed = store_root(&mut draft, &root)?;
    *state = draft;
    Ok(RecalSeasonReward {
        items,
        claimed: true,
        changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_season_reward_is_atomic_and_requires_three_completed_stages_in_e79() {
        let Some(path) = std::env::var_os("DTNEXT_RECAL_TEST_PACKAGE") else {
            return;
        };
        let package = Package::open(path).unwrap();
        let now = 1_797_650_000;
        let mut tables = RecalRuneTables::load(&package);
        let season_id = tables.seasons.keys().find(|key| key.ends_with("02")).cloned()
            .unwrap_or_else(|| tables.seasons.keys().last().unwrap().clone());
        let selected: Vec<_> = tables.seasons[&season_id].stages()
            .filter(|(_, stage)| stage.senior_medal_score > 0)
            .take(3)
            .map(|(id, stage)| (id.to_owned(), stage.senior_medal_score))
            .collect();
        assert_eq!(selected.len(), 3);
        assert_eq!(tables.senior_reward_medals(), 3);
        let mut state = PlayerState::default_minimal();
        state.set_dungeon_stage(&tables.unlock_level_ids[0], dtnext_state::DungeonStageField::State, 3).unwrap();
        tables.sync_progress(&mut state, now).unwrap();
        for (index, (id, score)) in selected.iter().enumerate() {
            let mut root = read_root(&mut state);
            let entry = ensure_stage_entry(&mut root, &season_id, id);
            entry["state"] = json!(i64::from(index < 2));
            entry["record"] = json!(score);
            store_root(&mut state, &root).unwrap();
        }
        assert!(gain_season_reward(&mut state, &tables, Some(&package), now, &season_id, 1).is_err());
        let (third, score) = &selected[2];
        apply_finish(&mut state, now, &season_id, third, true, *score, &[], 1).unwrap();
        let reward = tables.seasons.get_mut(&season_id).unwrap().senior_reward
            .replace(RewardBundle::new("bad", 1, "NONE")).unwrap();
        let before = state.storage_bytes();
        assert!(gain_season_reward(&mut state, &tables, Some(&package), now, &season_id, 1).is_err());
        assert_eq!(state.storage_bytes(), before);
        tables.seasons.get_mut(&season_id).unwrap().senior_reward = Some(reward);
        for tier in [0, 1] {
            let first = gain_season_reward(&mut state, &tables, Some(&package), now, &season_id, tier).unwrap();
            assert!(first.claimed && first.changed && !first.items.is_empty());
            let after = state.storage_bytes();
            let retry = gain_season_reward(&mut state, &tables, Some(&package), now, &season_id, tier).unwrap();
            assert!(retry.claimed && !retry.changed && retry.items.is_empty());
            assert_eq!(state.storage_bytes(), after);
        }
    }
}
