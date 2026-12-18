mod content;
mod squad;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::medal::stat_number;
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use self::content::{find_season, seasons, Season, StageKind};
use crate::activities::shared::stages::resolve_stage_at;
use dtnext_rules_core::stage::stage_conditions_satisfied;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::medal_progress::{
    record_battle_stats, settle_activity_medal_group, settle_ungrouped_activity_medals,
    BattleMedalStats,
};
use dtnext_rules_core::report::{
    decrypt_battle_data, login_time_of, merge_activity_battle_stats, report_fields,
};
use crate::RuleError;

const EXT: &str = "vecBreak";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Original,
    V2,
}

impl Version {
    fn activity_key(self) -> &'static str {
        match self {
            Self::Original => "VEC_BREAK",
            Self::V2 => "VEC_BREAK_V2",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BattleMode {
    Offense,
    Defense,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Battle {
    mode: BattleMode,
    activity_id: String,
    stage_id: String,
    battle_id: String,
    started_at: i64,
    login_time: i64,
    slots: Vec<Value>,
    squad: Vec<Value>,
    assist_char: Value,
    buffs: Vec<String>,
}

pub struct StartBattle<'a> {
    pub version: Version,
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub squad: &'a Value,
    pub assist: &'a Value,
    pub mode: BattleMode,
    pub battle_id: &'a str,
}

#[derive(Default)]
pub struct Finish {
    pub accepted: bool,
    pub ms_before: i64,
    pub ms_after: i64,
    pub fin_ts: i64,
    pub unlocked_stages: Vec<String>,
    pub medals: Vec<String>,
    pub rewards: Vec<Value>,
    pub first_rewards: Vec<Value>,
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

fn activity_error() -> RuleError {
    RuleError::bad_request("矢量突破赛季未开放")
}

fn entry_open(state: &mut PlayerState, package: &Package, season: &Season<'_>, now: i64) -> bool {
    season
        .stages
        .iter()
        .filter_map(|(stage_id, kind)| match kind {
            StageKind::Offense(level) => Some((*level, *stage_id)),
            _ => None,
        })
        .min()
        .is_some_and(|(_, id)| {
            if let Some(stage) = season.original_stage(id) {
                return stage_state(state, &stage.prerequisite) >= 2;
            }
            resolve_stage_at(package, id, now)
                .is_some_and(|stage| stage_conditions_satisfied(state, &stage.unlock_conditions))
        })
}

pub fn version(package: &Package, id: &str) -> Option<Version> {
    find_season(package, id).map(|season| season.version())
}

pub(crate) fn stage_belongs(package: &Package, stage: &str) -> bool {
    let Some((id, _)) = stage.split_once('_') else {
        return false;
    };
    (id == "act1vecb" || id.ends_with("break"))
        && find_season(package, id).is_some_and(|season| season.kind(stage).is_some())
}

fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
}

fn read_season(state: &mut PlayerState, season: &Season<'_>) -> Value {
    state
        .get(&["activity", season.version().activity_key(), season.id])
        .filter(Value::is_object)
        .unwrap_or_else(|| match season.version() {
            Version::Original => {
                json!({"milestone":{"point":0,"got":[]},"buffDict":{},"defend":{}})
            }
            Version::V2 => {
                json!({"milestone":{"point":0,"got":[]},"activatedBuff":[],"defendStages":{}})
            }
        })
}

fn write_season(
    state: &mut PlayerState,
    season: &Season<'_>,
    node: Value,
) -> Result<(), RuleError> {
    state.set_value(
        &["activity", season.version().activity_key(), season.id],
        node,
    )?;
    Ok(())
}

fn slots_at<'a>(season: &Season<'_>, node: &'a Value, stage: &str) -> &'a [Value] {
    let slots = match season.version() {
        Version::Original => &node["defend"][stage],
        Version::V2 => &node["defendStages"][stage]["defendSquad"],
    };
    slots.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn write_defend_slots(season: &Season<'_>, node: &mut Value, stage: &str, slots: &[Value]) {
    match season.version() {
        Version::Original => node["defend"][stage] = json!(slots),
        Version::V2 => node["defendStages"][stage]["defendSquad"] = json!(slots),
    }
}

fn occupied(season: &Season<'_>, node: &Value, stage: &str) -> bool {
    slots_at(season, node, stage)
        .iter()
        .any(|slot| slot["charInstId"].as_i64().is_some_and(|id| id > 0))
}

fn excluded_chars(
    state: &mut PlayerState,
    season: &Season<'_>,
    node: &Value,
    except: Option<&str>,
) -> BTreeSet<String> {
    season
        .stages
        .iter()
        .filter(|(stage, kind)| *kind == StageKind::Defense && Some(*stage) != except)
        .flat_map(|(stage, _)| slots_at(season, node, stage))
        .filter_map(|slot| squad::char_identity(state, slot.get("charInstId")?.as_i64()?))
        .collect()
}

fn active_buffs(node: &Value) -> Vec<String> {
    node["activatedBuff"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

fn available_buff<'a>(season: &Season<'a>, node: &Value, buff: &str) -> Option<&'a str> {
    if !season.buff_known(buff) {
        return None;
    }
    season
        .stages
        .iter()
        .filter_map(|(stage, kind)| {
            (*kind == StageKind::Defense && occupied(season, node, stage))
                .then(|| season.defense(stage))
                .flatten()
        })
        .find_map(|defense| (defense.buff == buff).then_some(defense.group))
}

fn valid_buffs(season: &Season<'_>, node: &Value, ids: &[String]) -> Vec<String> {
    let mut groups = BTreeSet::new();
    ids.iter()
        .filter(|id| available_buff(season, node, id).is_some_and(|group| groups.insert(group)))
        .take(season.buff_limit())
        .cloned()
        .collect()
}

fn equipped_buffs(season: &Season<'_>, node: &Value) -> Vec<String> {
    if season.version() == Version::Original {
        return season
            .stages
            .iter()
            .filter(|(stage, kind)| *kind == StageKind::Defense && occupied(season, node, stage))
            .filter_map(|(stage, _)| Some(season.defense(stage)?.buff.to_owned()))
            .collect();
    }
    valid_buffs(season, node, &active_buffs(node))
}

fn update_buffs(season: &Season<'_>, node: &mut Value) {
    match season.version() {
        Version::Original => {
            node["buffDict"] = Value::Object(
                season
                    .stages
                    .iter()
                    .filter_map(|(stage, _)| {
                        let buff = season.defense(stage)?.buff;
                        Some((
                            buff.to_owned(),
                            json!({"state": i64::from(occupied(season, node, stage))}),
                        ))
                    })
                    .collect(),
            );
        }
        Version::V2 => node["activatedBuff"] = json!(equipped_buffs(season, node)),
    }
}

fn stage_open(
    state: &mut PlayerState,
    package: &Package,
    season: &Season<'_>,
    node: &Value,
    id: &str,
    kind: StageKind,
    now: i64,
) -> bool {
    if let Some(stage) = season.original_stage(id) {
        return now >= stage.start && stage_state(state, &stage.prerequisite) >= 2;
    }
    if package
        .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, id)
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
    if !resolve_stage_at(package, id, now)
        .is_some_and(|stage| stage_conditions_satisfied(state, &stage.unlock_conditions))
    {
        return false;
    }
    if kind == StageKind::Defense {
        return season.defense(id).is_some_and(|info| {
            now >= info.start
                && info
                    .ordered_stages
                    .iter()
                    .position(|stage| *stage == id)
                    .is_some_and(|index| {
                        info.ordered_stages[..index]
                            .iter()
                            .all(|stage| occupied(season, node, stage))
                    })
        });
    }
    true
}

fn update_available_stages(
    state: &mut PlayerState,
    package: &Package,
    season: &Season<'_>,
    node: &Value,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    if !(season.start..=season.end).contains(&now) {
        return Ok(unlocked);
    }
    for &(id, kind) in &season.stages {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path) && stage_open(state, package, season, node, id, kind, now) {
            state.seed_dungeon_stage(id)?;
            unlocked.push(id.to_owned());
        }
    }
    Ok(unlocked)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    // 初代赛季过期后仍需清理存档，只有 V2 可在展开关卡前排除。
    for season in seasons(package, Some(now)) {
        if now > season.reward_end && season.version() == Version::Original {
            state.remove_value_with_delta(&[
                "activity",
                season.version().activity_key(),
                season.id,
            ])?;
            ext_remove(state, &[EXT, "replacement", season.id])?;
            if ext_get(state, &[EXT, "pending"])
                .is_some_and(|pending| pending["activityId"].as_str() == Some(season.id))
            {
                ext_remove(state, &[EXT, "pending"])?;
            }
            continue;
        }
        if !(season.start..=season.reward_end).contains(&now) {
            continue;
        }
        if entry_open(state, package, &season, now) {
            let mut node = read_season(state, &season);
            update_buffs(&season, &mut node);
            update_available_stages(state, package, &season, &node, now)?;
            write_season(state, &season, node)?;
        }
    }
    Ok(())
}

fn playable_season<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    version: Version,
    activity_id: &str,
    now: i64,
) -> Result<Season<'a>, RuleError> {
    find_season(package, activity_id)
        .filter(|season| season.version() == version)
        .filter(|season| (season.start..=season.end).contains(&now))
        .filter(|season| entry_open(state, package, season, now))
        .ok_or_else(activity_error)
}

pub fn change_buff(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    now: i64,
    buffs: &[String],
) -> Result<(), RuleError> {
    let season = playable_season(state, package, Version::V2, activity_id, now)?;
    let mut node = read_season(state, &season);
    if valid_buffs(&season, &node, buffs).len() != buffs.len() {
        return Err(RuleError::bad_request(
            "战备补给未解锁、同组重复或超过装配上限",
        ));
    }
    node["activatedBuff"] = json!(buffs);
    write_season(state, &season, node)
}

pub fn set_defend(
    state: &mut PlayerState,
    package: &Package,
    version: Version,
    activity_id: &str,
    stage_id: &str,
    now: i64,
    slots: &Value,
) -> Result<(), RuleError> {
    let season = playable_season(state, package, version, activity_id, now)?;
    let info = season
        .defense(stage_id)
        .ok_or_else(|| RuleError::bad_request("未知驻防点"))?;
    let mut node = read_season(state, &season);
    let slots = slots
        .as_array()
        .map(Vec::as_slice)
        .or_else(|| (version == Version::Original && slots.is_null()).then_some(&[]))
        .ok_or_else(|| RuleError::bad_request("驻防编队必须为数组"))?;
    let slots: Vec<_> = slots
        .iter()
        .map(|slot| squad::stationed_slot(state, slot))
        .collect::<Result<_, _>>()?;
    let pending = [EXT, "replacement", season.id, stage_id];
    if slots.is_empty() {
        if let Some(index) = info
            .ordered_stages
            .iter()
            .position(|stage| *stage == stage_id)
        {
            for stage in &info.ordered_stages[index..] {
                if occupied(&season, &node, stage) {
                    write_defend_slots(&season, &mut node, stage, &[]);
                }
                ext_remove(state, &[EXT, "replacement", season.id, stage])?;
            }
        }
    } else {
        let excluded = excluded_chars(state, &season, &node, Some(stage_id));
        let mut seen = BTreeSet::new();
        if slots.len() > info.limit
            || slots
                .iter()
                .any(|(id, _)| excluded.contains(id) || !seen.insert(id))
        {
            return Err(RuleError::bad_request(
                "驻防编队人数超限或干员已在其他控制点驻防",
            ));
        }
        let slots: Vec<_> = slots.into_iter().map(|(_, slot)| slot).collect();
        if slots != slots_at(&season, &node, stage_id) {
            if !stage_open(
                state,
                package,
                &season,
                &node,
                stage_id,
                StageKind::Defense,
                now,
            ) || ext_get(state, &pending).as_ref().and_then(Value::as_array) != Some(&slots)
            {
                return Err(RuleError::bad_request("替换驻防队伍须使用该队伍通关"));
            }
            write_defend_slots(&season, &mut node, stage_id, &slots);
        }
        ext_remove(state, &pending)?;
    }
    update_buffs(&season, &mut node);
    update_available_stages(state, package, &season, &node, now)?;
    write_season(state, &season, node)
}

pub fn start_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: StartBattle<'_>,
) -> Result<(), RuleError> {
    let season = playable_season(state, package, request.version, request.activity_id, now)?;
    let node = read_season(state, &season);
    let kind = season
        .kind(request.stage_id)
        .filter(|kind| (*kind == StageKind::Defense) == (request.mode == BattleMode::Defense))
        .ok_or_else(|| RuleError::bad_request("关卡与矢量突破赛季或战斗类型不符"))?;
    if !stage_open(state, package, &season, &node, request.stage_id, kind, now) {
        return Err(RuleError::bad_request("矢量突破关卡未解锁或尚未开放"));
    }
    let limit = if kind == StageKind::Defense {
        season
            .defense(request.stage_id)
            .map_or(0, |info| info.limit)
    } else {
        12
    };
    let except = (kind == StageKind::Defense).then_some(request.stage_id);
    let excluded = excluded_chars(state, &season, &node, except);
    let (slots, squad) = squad::player_squad(state, request.squad, &excluded, limit)?;
    for tmpl in slots
        .iter()
        .filter_map(|slot| slot["currentTmpl"].as_str())
        .filter(|id| !id.is_empty())
    {
        if !dtnext_rules_core::character::template_unlocked(state, package, tmpl) {
            return Err(RuleError::bad_request("出战干员形态未解锁"));
        }
    }
    let assist_char = squad::assist_snapshot(request.assist, &squad, &excluded)?;
    if request.mode == BattleMode::Defense && !assist_char.is_null() {
        return Err(RuleError::bad_request("特别战线不能使用助战"));
    }
    let buffs = if request.mode == BattleMode::Offense && season.buff_available_in(request.stage_id)
    {
        equipped_buffs(&season, &node)
    } else {
        Vec::new()
    };
    if slots.len() + usize::from(!assist_char.is_null()) == 0 {
        return Err(RuleError::bad_request("矢量突破编队至少需要一名干员"));
    }
    let battle = Battle {
        mode: request.mode,
        activity_id: season.id.to_owned(),
        stage_id: request.stage_id.to_owned(),
        battle_id: request.battle_id.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
        slots,
        squad,
        assist_char,
        buffs,
    };
    let mut stage = state
        .dungeon_stage_entry(request.stage_id)?
        .unwrap_or_else(|| DungeonStageEntry::new(request.stage_id));
    stage.set(DungeonStageField::StartTimes, stat_number(stage.field_value(DungeonStageField::StartTimes)).saturating_add(1));
    state.put_dungeon_stage_entry(stage)?;
    ext_set(
        state,
        &[EXT, "pending"],
        serde_json::to_value(battle)?,
    )?;
    Ok(())
}

pub fn start_original_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
    assist: &Value,
    battle_id: &str,
) -> Result<(), RuleError> {
    let (activity_id, _) = stage_id
        .split_once('_')
        .ok_or_else(|| RuleError::bad_request("未知矢量突破关卡"))?;
    let season = find_season(package, activity_id)
        .filter(|season| season.version() == Version::Original)
        .ok_or_else(activity_error)?;
    let mode = match season.kind(stage_id) {
        Some(StageKind::Offense(_)) => BattleMode::Offense,
        Some(StageKind::Defense) => BattleMode::Defense,
        _ => return Err(RuleError::bad_request("未知矢量突破关卡")),
    };
    start_battle(
        state,
        package,
        now,
        StartBattle {
            version: Version::Original,
            activity_id,
            stage_id,
            squad,
            assist,
            mode,
            battle_id,
        },
    )
}

fn best_record(
    state: &mut PlayerState,
    season: &Season<'_>,
    battle: &Battle,
    level: i64,
    now: i64,
) -> Result<(), RuleError> {
    let path = [EXT, "records", season.id];
    if let Some(current) = ext_get(state, &path) {
        let current_level = match current["stageId"].as_str().and_then(|id| season.kind(id)) {
            Some(StageKind::Offense(level)) => level,
            _ => 0,
        };
        let current_buffs = current["buff"].as_array().map_or(0, Vec::len);
        let current_ts = stat_number(current.get("showTs"));
        if level < current_level
            || (level == current_level
                && (battle.buffs.len() > current_buffs
                    || (battle.buffs.len() == current_buffs && now < current_ts)))
        {
            return Ok(());
        }
    }
    ext_set(
        state,
        &path,
        json!({
            "stageId": battle.stage_id,
            "buff": battle.buffs,
            "showTs": now,
            "squad": battle.squad,
            "assistChar": battle.assist_char,
        }),
    )?;
    Ok(())
}

fn settle_defense(
    state: &mut PlayerState,
    season: &Season<'_>,
    node: &mut Value,
    battle: &Battle,
    limited: bool,
    now: i64,
) -> Result<(), RuleError> {
    let stage = battle.stage_id.as_str();
    let previous = &node["defendStages"][stage];
    let stationed = occupied(season, node, stage);
    let prior_limited = stat_number(previous.get("recvTimeLimited")) != 0;
    let previous_slots = slots_at(season, node, stage).to_vec();
    let mut assigned = false;
    let replacement = [EXT, "replacement", season.id, stage];
    // 另一条驻防指令可能在开战后撤走上级点或占用了本队干员。
    if let Some(info) = season.defense(stage) {
        let excluded = excluded_chars(state, season, node, Some(stage));
        let valid = info
            .ordered_stages
            .iter()
            .position(|id| *id == stage)
            .is_some_and(|index| {
                info.ordered_stages[..index]
                    .iter()
                    .all(|id| occupied(season, node, id))
            })
            && battle.slots.iter().all(|slot| {
                slot["charInstId"]
                    .as_i64()
                    .and_then(|id| squad::char_identity(state, id))
                    .is_some_and(|id| !excluded.contains(&id))
            })
            && now <= season.end;
        if valid && !stationed {
            assigned = true;
        } else if valid && battle.slots != previous_slots {
            ext_set(state, &replacement, json!(battle.slots))?;
        }
        if !valid || assigned || battle.slots == previous_slots {
            ext_remove(state, &replacement)?;
        }
    }
    if season.version() == Version::Original {
        if assigned {
            write_defend_slots(season, node, stage, &battle.slots);
        }
        update_buffs(season, node);
        return Ok(());
    }
    node["defendStages"][stage] = json!({
        "stageId": stage,
        "recvNormal": true,
        "recvTimeLimited": prior_limited || limited,
        "defendSquad": if assigned { &battle.slots } else { &previous_slots },
    });
    if assigned {
        if let Some(info) = season.defense(stage) {
            let mut requested = active_buffs(node);
            requested.push(info.buff.to_owned());
            node["activatedBuff"] = json!(valid_buffs(season, node, &requested));
        }
    }
    Ok(())
}

pub fn finish_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    version: Version,
    mode: Option<BattleMode>,
    data: &str,
    battle_data: &Value,
) -> Result<Finish, RuleError> {
    let Some(battle) = ext_get(state, &[EXT, "pending"])
        .and_then(|value| serde_json::from_value::<Battle>(value).ok())
        .filter(|pending| mode.is_none_or(|mode| pending.mode == mode))
    else {
        return Ok(Finish::default());
    };
    let Some(season) =
        find_season(package, &battle.activity_id).filter(|season| season.version() == version)
    else {
        return Ok(Finish::default());
    };
    let Some(kind) = season.kind(&battle.stage_id) else {
        return Ok(Finish::default());
    };
    let mut node = read_season(state, &season);
    let point = stat_number(node["milestone"].get("point")).max(0);
    let mut outcome = Finish {
        ms_before: point,
        ms_after: point,
        ..Finish::default()
    };
    if now < battle.started_at || now > season.reward_end {
        return Ok(outcome);
    }
    if battle_data
        .get("isCheat")
        .is_some_and(|flag| stat_number(Some(flag)) != 0)
    {
        return Err(RuleError::bad_request("矢量突破战报校验失败"));
    }
    let mut report = decrypt_battle_data(data, battle.login_time)
        .map_err(|_| RuleError::bad_request("矢量突破战报解密失败"))?;
    let (battle_id, rank, _) = report_fields(&report);
    if battle_id != battle.battle_id
        || report
            .get("stageId")
            .and_then(Value::as_str)
            .is_some_and(|id| id != battle.stage_id)
        || !(1..=3).contains(&rank)
    {
        return Ok(outcome);
    }
    let mut stage = state
        .dungeon_stage_entry(&battle.stage_id)?
        .unwrap_or_else(|| DungeonStageEntry::new(&battle.stage_id));
    let previous = stat_number(stage.field_value(DungeonStageField::State));
    let clear = rank >= 2;
    stage.set(DungeonStageField::State, previous.max(rank));
    if clear {
        let first = previous < 2
            && stat_number(node["defendStages"][&battle.stage_id].get("recvNormal")) == 0;
        stage.set(DungeonStageField::CompleteTimes, stat_number(stage.field_value(DungeonStageField::CompleteTimes)).saturating_add(1));
        let (points, timed) = season.points(&battle.stage_id, first, now);
        let cap = season
            .milestones(package)
            .iter()
            .filter(|row| row.available <= now)
            .map(|row| row.points)
            .max()
            .unwrap_or(0);
        outcome.ms_after = point
            .saturating_add(points)
            .saturating_add(timed)
            .min(cap)
            .max(point);
        node["milestone"]["point"] = json!(outcome.ms_after);
        if let Some(item) = season.original_point_item() {
            let earned = outcome.ms_after - point;
            let normal = season.points(&battle.stage_id, false, now).0.min(earned);
            let first_bonus = earned - normal;
            if normal > 0 {
                outcome
                    .rewards
                    .push(json!({"id": item, "type": "ACTIVITY_ITEM", "count": normal}));
            }
            if first_bonus > 0 {
                outcome
                    .first_rewards
                    .push(json!({"id": item, "type": "ACTIVITY_ITEM", "count": first_bonus}));
            }
        }
        match kind {
            StageKind::Defense => {
                settle_defense(state, &season, &mut node, &battle, timed > 0, now)?
            }
            StageKind::Offense(level) => {
                if version == Version::V2 {
                    best_record(state, &season, &battle, level, now)?;
                    if previous < 3 && rank == 3 {
                        let key = [EXT, "medalClear", &battle.stage_id];
                        if ext_get(state, &key).is_none() {
                            ext_set(state, &key, json!(battle.buffs))?;
                        }
                    }
                }
            }
            StageKind::Hard => {}
        }
    }
    state.put_dungeon_stage_entry(stage)?;
    ext_remove(state, &[EXT, "pending"])?;
    outcome.accepted = true;
    outcome.fin_ts = now;
    if clear {
        outcome.unlocked_stages = update_available_stages(state, package, &season, &node, now)?;
        write_season(state, &season, node)?;
        merge_activity_battle_stats(&mut report, Some(battle_data));
        let stats = &report["battleData"]["stats"];
        outcome.medals = record_battle_stats(
            state,
            package,
            now,
            battle.started_at,
            &BattleMedalStats {
                stage_id: &battle.stage_id,
                complete_state: rank,
                enemy_stats: &stats["enemyStats"],
                char_stats: &stats["charStats"],
                extra_info: &stats["extraBattleInfo"],
                total_heal: stat_number(stats.get("totalHeal")).max(0),
                deepsea_tech: None,
            },
        )?
        .achieved;
        outcome
            .medals
            .extend(settle_medals(state, package, now, &season)?);
    }
    Ok(outcome)
}

fn settle_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    season: &Season<'_>,
) -> Result<Vec<String>, RuleError> {
    match season.version() {
        Version::Original => settle_ungrouped_activity_medals(state, package, now, season.id),
        Version::V2 => settle_activity_medal_group(state, package, now, season.medal_group),
    }
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let season = find_season(package, activity_id)
        .filter(|season| (season.start..=season.reward_end).contains(&now))
        .filter(|season| entry_open(state, package, season, now))
        .ok_or_else(activity_error)?;
    let mut node = read_season(state, &season);
    let points = stat_number(node["milestone"].get("point"));
    let mut got = node["milestone"]["got"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let available: Vec<_> = season
        .milestones(package)
        .into_iter()
        .filter(|row| {
            row.available <= now
                && row.points <= points
                && milestone_id.is_none_or(|id| id == row.id)
        })
        .collect();
    if milestone_id.is_some() && available.is_empty() {
        return Err(RuleError::bad_request("突破里程碑尚未达成或奖励未开放"));
    }
    let mut milestones = Vec::new();
    let mut rewards = Vec::new();
    for row in available {
        if !got.iter().any(|id| id.as_str() == Some(row.id)) {
            got.push(json!(row.id));
            milestones.push(row.id.to_owned());
            rewards.push(row.reward);
        }
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    let medals = if milestones.is_empty() {
        Vec::new()
    } else {
        node["milestone"]["got"] = Value::Array(got);
        write_season(state, &season, node)?;
        settle_medals(state, package, now, &season)?
    };
    Ok(Claim {
        milestones,
        items,
        medals,
    })
}

pub fn season_record(state: &mut PlayerState, package: Option<&Package>, now: i64) -> Value {
    let mut records = Map::new();
    for season in package
        .into_iter()
        .flat_map(|package| seasons(package, None))
        .filter(|season| season.version() == Version::V2)
    {
        if season.start > now {
            continue;
        }
        let node = read_season(state, &season);
        let mut stage_info = Map::new();
        let mut best = None;
        for &(stage, kind) in &season.stages {
            let mut rank = stage_state(state, stage);
            if rank < 2
                && kind == StageKind::Defense
                && stat_number(node["defendStages"][stage].get("recvNormal")) != 0
            {
                rank = 3;
            }
            if let StageKind::Offense(level) = kind {
                if rank >= 2 && best.is_none_or(|(current, _)| level > current) {
                    best = Some((level, stage));
                }
            }
            stage_info.insert(stage.to_owned(), json!({"stageId":stage,"state":rank}));
        }
        let frozen = ext_get(state, &[EXT, "records", season.id]);
        let frozen_stage = frozen
            .as_ref()
            .and_then(|record| record["stageId"].as_str());
        let best_record = if best.is_some_and(|(_, stage)| Some(stage) != frozen_stage) {
            let stage = best.map(|(_, id)| id).unwrap_or_default();
            json!({
                "stageId": stage,
                "buff": stored_medal_clear(state, stage).unwrap_or_default(),
                "showTs": stat_number(node.get("bestShowTs")).max(stat_number(node["milestone"].get("bestShowTs"))),
                "squad": [],
                "assistChar": null,
            })
        } else {
            frozen.unwrap_or(Value::Null)
        };
        records.insert(
            season.id.to_owned(),
            json!({"bestRecord":best_record,"stageInfo":stage_info}),
        );
    }
    Value::Object(records)
}

pub fn stored_medal_clear(state: &mut PlayerState, stage_id: &str) -> Option<Vec<String>> {
    serde_json::from_value(ext_get(state, &[EXT, "medalClear", stage_id])?).ok()
}
