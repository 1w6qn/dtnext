mod content;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::medal::stat_number;
use dtnext_state::{DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use self::content::{rows, season, seasons, strings, wave_rewards, Season};
use crate::battle::{resolve_stage_at, stage_conditions_satisfied};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::medal_progress::{record_battle_stats, BattleMedalStats};
use crate::mission::{
    record_boss_rush_battle, refresh_boss_rush_missions, BossRushBattleMissionCtx,
};
use dtnext_rules_core::report::{
    decrypt_battle_data, login_time_of, merge_activity_battle_stats, report_fields,
};
use crate::{GrantedItem, RuleError};
use dtnext_rules_core::squad;

const TYPE: &str = "BOSS_RUSH";
pub const MAIN_ENTRY: &str = "main_01-10";
const PENDING: &[&str] = &["bossRush", "pending"];
const WAVE_STAT: &str = "SIMPLE,trap_091_brctrl,bossrush_finished_wave";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Battle {
    id: String,
    activity: String,
    stage: String,
    team: String,
    relic: String,
    own_slots: Value,
    assist_char: String,
    started_at: i64,
    login_time: i64,
}

pub struct Start<'a> {
    pub battle_id: &'a str,
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub team_id: &'a str,
    pub own_slots: &'a Value,
    pub assist: &'a Value,
}

#[derive(Default)]
pub struct Finish {
    pub accepted: bool,
    pub wave: i64,
    pub milestone_before: i64,
    pub milestone_add: i64,
    pub is_milestone_max: bool,
    pub token_add: i64,
    pub is_token_max: bool,
    pub unlocked_stages: Vec<String>,
    pub rewards: Vec<Value>,
    pub first_rewards: Vec<Value>,
    pub medals: Vec<String>,
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    content::is_activity(package, id)
}

pub fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    season(package, id).is_some_and(|season| (season.start..=season.reward_end).contains(&now))
}

pub(crate) fn stage_belongs(package: &Package, stage: &str) -> bool {
    stage
        .split_once('_')
        .is_some_and(|(id, _)| id.ends_with("bossrush") && is_activity(package, id))
}

fn entry_open(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

fn stage_open(
    state: &mut PlayerState,
    package: &Package,
    season: &Season<'_>,
    stage_id: &str,
    now: i64,
) -> bool {
    if !(season.start..=season.end).contains(&now) {
        return false;
    }
    if package
        .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id)
        .is_some_and(|row| {
            now < row.i64("StartTs").unwrap_or(season.start)
                || now
                    > row
                        .i64("EndTs")
                        .filter(|end| *end > 0)
                        .unwrap_or(season.end)
        })
    {
        return false;
    }
    let Some(stage) = resolve_stage_at(package, stage_id, now) else {
        return false;
    };
    let zone = rows(season.detail.list("ZoneAdditionDataMap"))
        .find(|row| row.str("Key") == Some(stage.zone_id.as_str()))
        .and_then(|row| row.table("Value"));
    zone.is_some_and(|row| now >= row.i64("DisplayStartTime").unwrap_or(season.start))
        && stage_conditions_satisfied(state, &stage.unlock_conditions)
}

fn initialize(state: &mut PlayerState, season: &Season<'_>) -> Result<(), RuleError> {
    let id = season.id;
    if state.get(&["activity", TYPE, id]).is_none() {
        state.set_value(
            &["activity", TYPE, id],
            json!({
                "milestone": {"point": 0, "got": []},
                "relic": {"token": {"current": 0, "total": 0}, "level": {}, "select": ""},
                "best": {},
            }),
        )?;
    }
    let defaults = season
        .constants()
        .and_then(|row| row.list("DefaultRelictList"));
    for relic in strings(defaults) {
        unlock_relic(state, season, relic)?;
    }
    Ok(())
}

fn unlock_relic(
    state: &mut PlayerState,
    season: &Season<'_>,
    relic: &str,
) -> Result<(), RuleError> {
    let path = ["activity", TYPE, season.id, "relic", "level", relic];
    if state.get_i64(&path).unwrap_or(0) <= 0 && season.upgrade_cost(relic, 1).is_some() {
        state.set_i64(&path, 1)?;
    }
    Ok(())
}

pub(crate) fn unlock_mission_relics(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    mission_id: &str,
) -> Result<(), RuleError> {
    if let Some(season) = season(package, id) {
        for relic in season
            .relics()
            .filter(|row| row.str("RelicTaskId") == Some(mission_id))
        {
            if let Some(id) = relic.str("RelicId") {
                unlock_relic(state, &season, id)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn add_mission_points(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    item_id: &str,
    points: i64,
) -> Result<(), RuleError> {
    if let Some(season) = season(package, id).filter(|season| {
        season
            .constants()
            .and_then(|row| row.str("MilestonePointId"))
            == Some(item_id)
    }) {
        let path = ["activity", TYPE, id, "milestone", "point"];
        let previous = state.get_i64(&path).unwrap_or(0).max(0);
        let added = points
            .max(0)
            .min(season.point_cap().saturating_sub(previous).max(0));
        if added > 0 {
            state.set_i64(&path, previous + added)?;
        }
    }
    Ok(())
}

fn unlock_stages(
    state: &mut PlayerState,
    package: &Package,
    season: &Season<'_>,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut stages = Vec::new();
    if (season.start..=season.end).contains(&now) {
        for stage in season.stage_ids() {
            let path = ["dungeon", "stages", stage];
            if state.get(&path).is_none() && stage_open(state, package, season, stage, now) {
                state.seed_dungeon_stage(stage)?;
                stages.push(stage.to_owned());
            }
        }
    }
    Ok(stages)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut stages = Vec::new();
    if entry_open(state) {
        for season in
            seasons(package).filter(|season| (season.start..=season.reward_end).contains(&now))
        {
            initialize(state, &season)?;
            stages.extend(unlock_stages(state, package, &season, now)?);
            refresh_boss_rush_missions(state, package, season.id)?;
        }
    }
    Ok(stages)
}

fn active_season<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    id: &str,
    now: i64,
) -> Result<Season<'a>, RuleError> {
    season(package, id)
        .filter(|season| (season.start..=season.reward_end).contains(&now) && entry_open(state))
        .ok_or_else(|| RuleError::bad_request("引航者试炼未开放"))
}

pub fn select_relic(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    relic: &str,
) -> Result<(), RuleError> {
    let season = active_season(state, package, id, now)?;
    initialize(state, &season)?;
    if !relic.is_empty() {
        current_relic_level(state, &season, relic)?;
    }
    state.set_value(&["activity", TYPE, id, "relic", "select"], json!(relic))?;
    Ok(())
}

pub fn upgrade_relic(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    relic: &str,
) -> Result<(), RuleError> {
    let season = active_season(state, package, id, now)?;
    initialize(state, &season)?;
    let next = current_relic_level(state, &season, relic)?.saturating_add(1);
    let cost = season
        .upgrade_cost(relic, next)
        .ok_or_else(|| RuleError::bad_request("遏制单元已达最高等级"))?;
    let token = ["activity", TYPE, id, "relic", "token", "current"];
    let balance = state.get_i64(&token).unwrap_or(0);
    if balance < cost {
        return Err(RuleError::bad_request("数据黑盒不足"));
    }
    state.set_i64(&token, balance - cost)?;
    state.set_i64(&["activity", TYPE, id, "relic", "level", relic], next)?;
    Ok(())
}

fn current_relic_level(
    state: &mut PlayerState,
    season: &Season<'_>,
    relic: &str,
) -> Result<i64, RuleError> {
    let level = state
        .get_i64(&["activity", TYPE, season.id, "relic", "level", relic])
        .unwrap_or(0);
    if !season.relics().any(|row| row.str("RelicId") == Some(relic))
        || season.upgrade_cost(relic, level).is_none()
    {
        return Err(RuleError::bad_request("遏制单元未解锁"));
    }
    Ok(level)
}

pub(crate) fn fixed_team_chars(package: &Package, activity_id: &str, team_id: &str) -> Vec<String> {
    strings(
        season(package, activity_id)
            .and_then(|season| season.team(team_id))
            .and_then(|row| row.list("CharIdList")),
    )
    .map(str::to_owned)
    .collect()
}

fn char_identity(id: &str) -> &str {
    match id {
        "char_1001_amiya2" | "char_1037_amiya3" => "char_002_amiya",
        _ => id,
    }
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: Start<'_>,
) -> Result<(), RuleError> {
    let season = active_season(state, package, request.activity_id, now)?;
    let stage = season
        .stage(request.stage_id)
        .filter(|_| stage_open(state, package, &season, request.stage_id, now))
        .ok_or_else(|| RuleError::bad_request("试炼关卡未解锁或尚未开放"))?;
    let allowed: Vec<_> = strings(stage.list("TeamIdList")).collect();
    let team_id = request.team_id;
    let (team, limit) = if allowed.is_empty() && team_id.is_empty() {
        (None, 13)
    } else {
        let team = season
            .team(team_id)
            .filter(|_| allowed.contains(&team_id))
            .ok_or_else(|| RuleError::bad_request("试炼关卡不可使用该小队"))?;
        (Some(team), team.i64("MaxCharNum").unwrap_or(0))
    };
    let fixed: BTreeSet<String> = strings(team.and_then(|team| team.list("CharIdList")))
        .map(|id| char_identity(id).to_owned())
        .collect();
    let assist_base = request
        .assist
        .get("charId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let assist = request
        .assist
        .get("currentTmpl")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(assist_base);
    let slots = squad::parse_slots(request.own_slots)?;
    let count = slots.iter().flatten().count() + fixed.len() + usize::from(!assist_base.is_empty());
    if count == 0 || count as i64 > limit {
        return Err(RuleError::bad_request("试炼编队人数不符"));
    }
    let mut identities = fixed;
    if !assist_base.is_empty() && !identities.insert(char_identity(assist_base).to_owned()) {
        return Err(RuleError::bad_request("试炼助战干员与预选干员重复"));
    }
    for slot in slots.iter().flatten() {
        let char = state
            .get_str(&["troop", "chars", &slot.char_inst_id.to_string(), "charId"])
            .filter(|id| !id.is_empty() && slot.char_inst_id > 0)
            .ok_or_else(|| RuleError::bad_request("试炼编队包含未拥有的干员"))?;
        if !identities.insert(char_identity(&char).to_owned()) {
            return Err(RuleError::bad_request("试炼编队包含重复干员"));
        }
        if let Some(tmpl) = &slot.current_tmpl {
            if state
                .get(&[
                    "troop",
                    "chars",
                    &slot.char_inst_id.to_string(),
                    "tmpl",
                    tmpl,
                ])
                .is_none()
                || !dtnext_rules_core::character::template_unlocked(state, package, tmpl)
            {
                return Err(RuleError::bad_request("试炼编队干员形态未解锁"));
            }
        }
    }
    initialize(state, &season)?;
    unlock_stages(state, package, &season, now)?;
    refresh_boss_rush_missions(state, package, season.id)?;
    let relic = state
        .get_str(&["activity", TYPE, season.id, "relic", "select"])
        .unwrap_or_default();
    let battle = Battle {
        id: request.battle_id.to_owned(),
        activity: season.id.to_owned(),
        stage: request.stage_id.to_owned(),
        team: team_id.to_owned(),
        relic,
        own_slots: Value::Array(
            slots
                .iter()
                .map(|slot| slot.as_ref().map_or(Value::Null, squad::slot_json))
                .collect(),
        ),
        assist_char: assist.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
    };
    let mut entry = state.dungeon_stage_entry_with_defaults(request.stage_id);
    entry.set(DungeonStageField::StartTimes, stat_number(entry.field_value(DungeonStageField::StartTimes)).saturating_add(1));
    state.put_dungeon_stage_entry(entry)?;
    ext_set(
        state,
        PENDING,
        serde_json::to_value(battle)?,
    )?;
    Ok(())
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    data: &str,
    battle_data: &Value,
) -> Result<Finish, RuleError> {
    let Some(battle) = ext_get(state, PENDING)
        .and_then(|value| serde_json::from_value::<Battle>(value).ok())
        .filter(|battle| battle.activity == id && now >= battle.started_at)
    else {
        return Ok(Finish::default());
    };
    let Some(season) = season(package, id).filter(|season| now <= season.reward_end) else {
        return Ok(Finish::default());
    };
    if stat_number(battle_data.get("isCheat")) != 0 {
        return Ok(Finish::default());
    }
    let mut report = decrypt_battle_data(data, battle.login_time)
        .map_err(|_| RuleError::bad_request("引航者试炼战报解密失败"))?;
    let (battle_id, rank, _) = report_fields(&report);
    if battle_id != battle.id
        || !(1..=3).contains(&rank)
        || report
            .get("stageId")
            .and_then(Value::as_str)
            .is_some_and(|stage| stage != battle.stage)
    {
        return Ok(Finish::default());
    }
    merge_activity_battle_stats(&mut report, Some(battle_data));
    let (_, _, kills) = report_fields(&report);
    let stats = &report["battleData"]["stats"];
    let max_wave = season
        .drops(&battle.stage)
        .map(|(wave, _)| wave)
        .max()
        .unwrap_or(0);
    let clear = rank >= 2;
    let recorded_wave = stat_number(stats["extraBattleInfo"].get(WAVE_STAT));
    if max_wave <= 0 || !(0..=max_wave).contains(&recorded_wave) {
        return Ok(Finish::default());
    }
    // 通关由战斗结果确认，最终波次未切换到奖励阶段时可能缺少波次统计。
    let wave = if clear { max_wave } else { recorded_wave };

    let mut entry = state.dungeon_stage_entry_with_defaults(&battle.stage);
    let previous = stat_number(entry.field_value(DungeonStageField::State));
    let first = clear && previous < 2;
    let mut rewards = Vec::new();
    let mut first_rewards = Vec::new();
    if let Some((_, drop)) = season.drops(&battle.stage).find(|(key, _)| *key == wave) {
        rewards = wave_rewards(package, drop, false);
        if first {
            first_rewards = wave_rewards(package, drop, true);
        }
    }
    let mut outcome = grant_battle_rewards(state, package, &season, now, rewards, first_rewards)?;
    outcome.accepted = true;
    outcome.wave = wave;
    entry.set(DungeonStageField::State, rank.max(previous));
    if clear {
        entry.set(DungeonStageField::CompleteTimes, stat_number(entry.field_value(DungeonStageField::CompleteTimes)).saturating_add(1));
    }
    state.put_dungeon_stage_entry(entry)?;
    if previous < 2 {
        let enemies: Vec<_> = stats["enemyList"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, _)| Value::String(id.clone()))
            .collect();
        if !enemies.is_empty() {
            crate::battle::write_dex_enemy(state, &battle.stage, enemies)?;
        }
    }
    let best = ["activity", TYPE, id, "best", &battle.stage];
    if wave > state.get_i64(&best).unwrap_or(0) {
        state.set_i64(&best, wave)?;
    }
    outcome.unlocked_stages = unlock_stages(state, package, &season, now)?;
    if clear {
        crate::mission::on_battle_finish(
            state,
            package,
            now,
            &crate::mission::BattleMissionCtx {
                stage_id: battle.stage.clone(),
                complete_state: rank,
                kills,
                assist_friend: !battle.assist_char.is_empty(),
                complete_times: 1,
                ..Default::default()
            },
        )?;
        outcome.medals = record_battle_stats(
            state,
            package,
            now,
            battle.started_at,
            &BattleMedalStats {
                stage_id: &battle.stage,
                complete_state: rank,
                enemy_stats: &stats["enemyStats"],
                char_stats: &stats["charStats"],
                extra_info: &stats["extraBattleInfo"],
                total_heal: stat_number(stats.get("totalHeal")).max(0),
                deepsea_tech: None,
            },
        )?
        .achieved;
    }
    record_boss_rush_battle(
        state,
        package,
        &BossRushBattleMissionCtx {
            activity_id: id,
            stage_id: &battle.stage,
            started_at: battle.started_at,
            complete_state: rank,
            wave,
            kills,
            relic_id: &battle.relic,
            team_id: &battle.team,
            squad: &battle.own_slots,
            assist_char: &battle.assist_char,
            stats,
        },
    )?;
    ext_remove(state, PENDING)?;
    Ok(outcome)
}

fn grant_battle_rewards(
    state: &mut PlayerState,
    package: &Package,
    season: &Season<'_>,
    now: i64,
    rewards: Vec<RewardBundle>,
    first_rewards: Vec<RewardBundle>,
) -> Result<Finish, RuleError> {
    let constants = season
        .constants()
        .ok_or_else(|| RuleError::internal("试炼奖励配置缺失"))?;
    let point_id = constants.str("MilestonePointId").unwrap_or("");
    let token_id = constants.str("RelicUpgradeItemId").unwrap_or("");
    let id = season.id;
    let point_path = ["activity", TYPE, id, "milestone", "point"];
    let token_total_path = ["activity", TYPE, id, "relic", "token", "total"];
    let token_current_path = ["activity", TYPE, id, "relic", "token", "current"];
    let point_before = state.get_i64(&point_path).unwrap_or(0).max(0);
    let token_before = state.get_i64(&token_total_path).unwrap_or(0).max(0);
    let point_cap = season.point_cap();
    let token_cap = season.token_cap();
    let mut point_add = 0;
    let mut token_add = 0;
    let mut grant = |bundles: Vec<RewardBundle>| -> Result<Vec<Value>, RuleError> {
        let mut items = Vec::new();
        let mut inventory = Vec::new();
        for bundle in bundles {
            let (added, room) = if bundle.id == point_id {
                (&mut point_add, point_cap.saturating_sub(point_before))
            } else if bundle.id == token_id {
                (&mut token_add, token_cap.saturating_sub(token_before))
            } else {
                inventory.push(bundle);
                continue;
            };
            let count = bundle.count.min((room - *added).max(0));
            if count > 0 {
                *added += count;
                items.push(
                    GrantedItem {
                        id: bundle.id,
                        count,
                        ty: bundle.item_type,
                    }
                    .to_json(),
                );
            }
        }
        items.extend(grant_rewards_with_chars(state, package, now, &inventory)?.reward_items);
        Ok(items)
    };
    let rewards = grant(rewards)?;
    let first_rewards = grant(first_rewards)?;
    if point_add > 0 {
        state.set_i64(&point_path, point_before + point_add)?;
    }
    if token_add > 0 {
        let current = state.get_i64(&token_current_path).unwrap_or(0).max(0);
        state.set_i64(&token_current_path, current.saturating_add(token_add))?;
        state.set_i64(&token_total_path, token_before + token_add)?;
    }
    Ok(Finish {
        milestone_before: point_before,
        milestone_add: point_add,
        is_milestone_max: point_before >= point_cap,
        token_add,
        is_token_max: token_before >= token_cap,
        rewards,
        first_rewards,
        ..Finish::default()
    })
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let season = active_season(state, package, id, now)?;
    let point = state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(0);
    let path = ["activity", TYPE, id, "milestone", "got"];
    let mut got = state
        .get(&path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let available: Vec<_> = season
        .milestones()
        .filter(|(key, need, _)| *need <= point && milestone_id.is_none_or(|id| id == *key))
        .collect();
    if milestone_id.is_some() && available.is_empty() {
        return Err(RuleError::bad_request("试炼之路奖励尚未达成"));
    }
    let mut milestones = Vec::new();
    let mut bundles = Vec::new();
    for (key, _, reward) in available {
        if !got.iter().any(|value| value.as_str() == Some(key)) {
            got.push(json!(key));
            milestones.push(key.to_owned());
            bundles.push(RewardBundle::from_record(package, reward));
        }
    }
    let items = grant_rewards_with_chars(state, package, now, &bundles)?.reward_items;
    if !milestones.is_empty() {
        state.set_value(&path, Value::Array(got))?;
    }
    Ok(Claim { milestones, items })
}
