// PRTS「全息作战矩阵」规定基础指标强制生效但不计分，批次开放后常驻。

pub use dtnext_data::tables::CRISIS_V2_TABLE;
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use super::progress;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_confirmed_bundle;

pub const RECAL_RUNE_FIELD: &str = "RecalRuneData";
pub const ROOT: &str = "recalRune";
pub const PENDING_BATTLE: &str = "pending";
/// 客户端 completeState 的成功值（CS State.PASSED）。
const COMPLETE_STATE_PASSED: i64 = 3;

#[derive(Debug, Clone)]
pub struct RecalStage {
    pub stage_id: String,
    pub junior_medal_score: i64,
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
    fn selection(&self, runes: &[String]) -> RuleResult<(Vec<String>, i64)> {
        let mut selected = BTreeSet::new();
        let mut groups = BTreeSet::new();
        let mut essential_groups = BTreeSet::new();
        let mut score = 0i64;
        for id in runes {
            let rune = self.runes.get(id).ok_or_else(|| {
                RuleError::bad_request(format!("全息作战矩阵指标不属于当前关卡：{id}"))
            })?;
            RuleError::reject_if(!selected.insert(id.as_str()), "全息作战矩阵指标重复")?;
            if let Some(group) = rune.group.as_deref() {
                RuleError::reject_if(!groups.insert(group), "全息作战矩阵指标互斥")?;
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
                RuleError::reject_if(!essential_groups.contains(group), "全息作战矩阵缺少基础组指标")?;
            } else if !selected.contains(id.as_str()) {
                // 固定指标不是可选项；即使请求未单列它，也保留在结算记录中。
                normalized.push(id.clone());
            }
        }
        Ok((normalized, score))
    }

    pub(crate) fn maximum_valid_score(&self) -> RuleResult<i64> {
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

    pub fn rune_count(&self) -> usize {
        self.runes.len()
    }
}

#[derive(Debug, Clone)]
pub struct RecalSeason {
    pub season_id: String,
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

    pub fn reward(&self, senior: bool) -> Option<&RewardBundle> {
        if senior {
            self.senior_reward.as_ref()
        } else {
            self.junior_reward.as_ref()
        }
    }

    pub fn stages(&self) -> impl Iterator<Item = (&str, &RecalStage)> {
        self.stages.iter().map(|(id, stage)| (id.as_str(), stage))
    }
}

#[derive(Debug, Clone, Default)]
pub struct RecalRuneTables {
    seasons: BTreeMap<String, RecalSeason>,
    unlock_level_ids: Vec<String>,
    junior_reward_medals: i64,
    senior_reward_medals: i64,
    new_seasons_open: bool,
}

impl RecalRuneTables {
    pub fn load(package: &Package) -> RuleResult<Self> {
        let Some(root) = package.root(CRISIS_V2_TABLE) else { return Ok(Self::default()) };
        let shared = root.table(RECAL_RUNE_FIELD).or_internal("全息作战矩阵配置缺失")?;
        let consts = shared.table("ConstData").or_internal("全息作战矩阵常量缺失")?;
        let levels = consts.list("UnlockLevelIds").or_internal("全息作战矩阵解锁条件缺失")?;
        let mut tables = Self {
            new_seasons_open: dtnext_rules_core::gamedata::feature_flag(package, "IsRecalRuneFuncEnabled")
                .or_internal("全息作战矩阵功能开关无效")?,
            junior_reward_medals: consts.require_i64("JuniorRewardMedalCount")?,
            senior_reward_medals: consts.require_i64("SeniorRewardMedalCount")?,
            unlock_level_ids: (0..levels.len())
                .map(|index| levels.str(index).filter(|s| !s.is_empty()).map(str::to_owned)
                    .or_internal("全息作战矩阵解锁关卡无效"))
                .collect::<RuleResult<_>>()?,
            ..Self::default()
        };
        for (season_id, season) in definitions(shared, "Seasons", "SeasonId")? {
            let start_ts = season.require_i64("StartTs")?;
            if start_ts <= 0 { continue; }
            let mut stages = BTreeMap::new();
            for (stage_id, stage) in definitions(season, "Stages", "StageId")? {
                let mut runes = BTreeMap::new();
                for (rune_id, rune) in definitions(stage, "Runes", "RuneId")? {
                    runes.insert(
                        rune_id,
                        RecalRune {
                            score: rune.require_i64("Score")?,
                            essential: rune.require_bool("Essential")?,
                            group: rune.nonempty_str("ExclusiveGroupId")
                                .map(str::to_owned),
                        },
                    );
                }
                stages.insert(
                    stage_id.clone(),
                    RecalStage {
                        stage_id,
                        junior_medal_score: stage.require_i64("JuniorMedalScore")?,
                        senior_medal_score: stage.require_i64("SeniorMedalScore")?,
                        runes,
                    },
                );
            }
            tables.seasons.insert(
                season_id.clone(),
                RecalSeason {
                    season_id,
                    start_ts,
                    junior_reward: Some(reward_bundle(&season, "JuniorReward", package)?),
                    senior_reward: Some(reward_bundle(&season, "SeniorReward", package)?),
                    stages,
                },
            );
        }
        Ok(tables)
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
    ) -> RuleResult<&RecalSeason> {
        let season = self
            .season(season_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知重构符文批次：{season_id}")))?;
        RuleError::reject_if(now < season.start_ts, "全息作战矩阵批次尚未开放")?;
        RuleError::reject_if(!self.unlock_level_ids.iter().any(|id| stage_cleared(state, id)), "尚未通关全息作战矩阵的解锁关卡")?;
        Ok(season)
    }

    pub(crate) fn playable_seasons(
        &self,
        state: &mut PlayerState,
        now: i64,
    ) -> Vec<&RecalSeason> {
        self.seasons
            .values()
            .filter(|season| {
                self.season_entry_open(state, &season.season_id)
                    && self.playable_season(state, &season.season_id, now).is_ok()
            })
            .collect()
    }

    fn season_entry_open(&self, state: &mut PlayerState, id: &str) -> bool {
        self.new_seasons_open || state.object_row(&[ROOT, "seasons", id]).is_some()
    }

    pub fn junior_reward_medals(&self) -> i64 {
        self.junior_reward_medals
    }

    pub fn senior_reward_medals(&self) -> i64 {
        self.senior_reward_medals
    }

    pub(crate) fn next_opening(&self, now: i64) -> i64 {
        if !self.new_seasons_open {
            return i64::MAX;
        }
        self.seasons.values().map(|season| season.start_ts)
            .filter(|&start| start > now).min().unwrap_or(i64::MAX)
    }

    /// 客户端需要玩家分区和关卡条目才能显示全息作战矩阵批次。
    pub fn sync_progress(&self, state: &mut PlayerState, now: i64) -> RuleResult {
        for season in self.seasons.values() {
            let id = season.season_id.as_str();
            if season.start_ts > now || season.stages.is_empty() || !self.season_entry_open(state, id) {
                continue;
            }
            for stage in season.stages.keys() {
                progress::seed(state, &[ROOT, "seasons", id, "stage", stage], empty_stage)?;
            }
            for tier in ["junior", "senior"] {
                progress::seed(state, &[ROOT, "seasons", id, "reward", tier], || json!(0))?;
            }
        }
        Ok(())
    }
}

fn definitions<'a>(
    parent: Record<'a>,
    field: &'static str,
    id: &'static str,
) -> RuleResult<BTreeMap<String, Record<'a>>> {
    let list = parent.list(field).or_internal("全息作战矩阵字典缺失")?;
    let mut result = BTreeMap::new();
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("全息作战矩阵条目无效")?;
        let key = entry.nonempty_str("Key").or_internal("全息作战矩阵条目缺少键")?;
        let row = entry.table("Value").or_internal("全息作战矩阵条目缺少值")?;
        if row.str(id) != Some(key) || result.insert(key.to_owned(), row).is_some() {
            return Err(RuleError::internal(format!("全息作战矩阵 {field} 键无效 {key}")));
        }
    }
    Ok(result)
}

fn reward_bundle(record: &Record<'_>, field: &str, package: &Package) -> RuleResult<RewardBundle> {
    let item = record.table(field).or_internal("全息作战矩阵奖励缺失")?;
    RewardBundle::try_from_record(package, item, |id| !id.is_empty())
        .map_err(|_| RuleError::internal("全息作战矩阵奖励无效"))
}

fn empty_stage() -> Value {
    json!({ "state": 0, "record": 0, "runes": [] })
}

fn num_i64(value: Option<&Value>) -> i64 {
    value
        .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|v| v as i64)))
        .unwrap_or(0)
}

fn pending_context(state: &mut PlayerState) -> RuleResult<(String, String, Vec<String>)> {
    let missing = || RuleError::bad_request("重构符文战斗上下文缺失或赛季/关卡不在数据表中");
    let pending = ext_get(state, &[ROOT, PENDING_BATTLE]).ok_or_else(missing)?;
    let id = |key| pending.field_str(key)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or_else(missing);
    let season = id("seasonId")?;
    let stage = id("stageId")?;
    let runes = pending["runes"].array_items().filter_map(Value::as_str).map(str::to_owned).collect();
    Ok((season, stage, runes))
}

#[derive(Debug, Clone)]
pub struct RecalBattleFinish {
    pub season_id: String,
    pub stage_id: String,
    pub state: i64,
    pub score: i64,
    pub new_record: bool,
    pub runes: Vec<String>,
    pub hp: i64,
    pub ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RecalSeasonReward {
    pub items: Vec<crate::GrantedItem>,
    pub claimed: bool,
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
) -> RuleResult {
    let season_id = season_id.trim();
    let stage_id = stage_id.trim();
    let season = tables.playable_season(state, season_id, now)?;
    RuleError::reject_if(!tables.season_entry_open(state, season_id), "全息作战当前不开放新批次")?;
    let stage = season
        .stage(stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知重构符文关卡：{}", label(stage_id))))?;
    let (runes, _) = stage.selection(runes)?;
    ext_set(
        state,
        &[ROOT, PENDING_BATTLE],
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
) -> RuleResult<RecalBattleFinish> {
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
        .filter(|payload| !payload.is_empty()).or_bad_request("战斗数据缺失：重建符文结算需要 data")?;
    let value = dtnext_rules_core::report::decrypt_battle_data(payload, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))?;
    let complete_state = num_i64(value.get("completeState"));
    let hp = num_i64(value["battleData"]["stats"].get("leftHp"));
    let completed = complete_state == COMPLETE_STATE_PASSED;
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
) -> RuleResult<RecalBattleFinish> {
    let path = [ROOT, "seasons", season_id, "stage", stage_id];
    let mut entry = state.get(&path).unwrap_or_else(empty_stage);
    let mut new_record = false;
    if completed {
        let old_record = entry.field_i64("record").unwrap_or(0);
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
    progress::write(state, &path, entry)?;
    ext_remove(state, &[ROOT, PENDING_BATTLE])?;
    Ok(RecalBattleFinish {
        season_id: season_id.to_string(),
        stage_id: stage_id.to_string(),
        state: i64::from(completed),
        score,
        new_record,
        runes: runes.to_vec(),
        hp,
        ts: now,
    })
}

struct SeasonAward<'a> {
    path: [&'a str; 5],
    need: i64,
    earned: i64,
    bundle: Option<&'a RewardBundle>,
}

impl SeasonAward<'_> {
    fn claim(&self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult<RecalSeasonReward> {
        if state.get_i64(&self.path) == Some(1) {
            return Ok(RecalSeasonReward { claimed: true, ..Default::default() });
        }
        if self.earned < self.need {
            return Err(RuleError::bad_request(format!(
                "重构符文赛季奖励未达成：已获 {} / 需 {} 枚奖章", self.earned, self.need
            )));
        }
        let reward = self.bundle.or_internal("重构符文赛季奖励配置缺失")?;
        let items = grant_confirmed_bundle(state, package, now, reward)?
            .or_internal("全息作战赛季奖励未能入库")?;
        let changed = progress::write(state, &self.path, json!(1))?;
        if changed {
            state.record_rule("全息作战赛季奖章达到领奖档位");
        }
        Ok(RecalSeasonReward { items, claimed: true, changed })
    }
}

impl RecalRuneTables {
    fn awards<'a>(&self, state: &mut PlayerState, season: &'a RecalSeason) -> [SeasonAward<'a>; 2] {
        let id = season.season_id.as_str();
        let mut awards = [
            SeasonAward {
                path: [ROOT, "seasons", id, "reward", "junior"],
                need: self.junior_reward_medals,
                earned: 0,
                bundle: season.reward(false),
            },
            SeasonAward {
                path: [ROOT, "seasons", id, "reward", "senior"],
                need: self.senior_reward_medals,
                earned: 0,
                bundle: season.reward(true),
            },
        ];
        if let Some(stages) = state.object_row(&[ROOT, "seasons", id, "stage"]) {
            for (key, stage) in season.stages() {
                let Some(entry) = stages.member(key).filter(|row| row.get_i64("state") == Some(1)) else {
                    continue;
                };
                let score = entry.get_i64_or_zero("record");
                let thresholds = [stage.junior_medal_score, stage.senior_medal_score];
                for (award, threshold) in awards.iter_mut().zip(thresholds) {
                    award.earned += i64::from(threshold > 0 && score >= threshold);
                }
            }
        }
        awards
    }

    pub(crate) fn settle_earned_rewards(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<usize> {
        let mut claims = 0;
        for season in self.playable_seasons(state, now) {
            for award in self.awards(state, season) {
                if award.need > 0 && award.earned >= award.need && award.bundle.is_some() {
                    claims += usize::from(award.claim(state, Some(package), now)?.changed);
                }
            }
        }
        Ok(claims)
    }
}

pub(crate) fn settle_earned_season_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<usize> {
    let tables = RecalRuneTables::load(package)?;
    state.try_update(|draft| tables.settle_earned_rewards(draft, package, now))
}

pub fn gain_season_reward(
    state: &mut PlayerState,
    tables: &RecalRuneTables,
    package: Option<&Package>,
    now: i64,
    season_id: &str,
    reward_type: i64,
) -> RuleResult<RecalSeasonReward> {
    let season_id = season_id.trim();
    let tier = match reward_type {
        0 => 0,
        1 => 1,
        other => {
            return Err(RuleError::bad_request(format!(
                "非法的重构符文奖励档位：{other}"
            )));
        }
    };
    let season = tables.playable_season(state, season_id, now)?;
    let awards = tables.awards(state, season);
    state.try_update(|draft| awards[tier].claim(draft, package, now))
}
