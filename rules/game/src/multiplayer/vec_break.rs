mod battle;
mod content;
mod defense;
mod squad;

pub use battle::{finish_battle, start_battle, start_original_battle};
use defense::{occupied, update_buffs};
pub use defense::{change_buff, set_defend};

use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::stage::stage_conditions_satisfied;
use dtnext_rules_core::medal::stat_number;
use dtnext_state::DungeonStageEntry;
use crate::combat::stage_progress;
use serde::{Deserialize, Serialize};
use self::content::{find_season, seasons, Season, StageKind};
use crate::activities::shared::stages::unlocked_stage;
use crate::ext::{ext_get, ext_read, ext_remove, ext_set};
use crate::reward_claim::{claimed, Medals, Request, Requirement};
use crate::BattleMedalStats;
use dtnext_rules_core::report::{
    decrypt_battle_data, login_time_of, merge_activity_battle_stats, report_fields,
};

const EXT: &str = "vecBreak";
const ORIGINAL_ACTIVITY: &str = "act1vecb";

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

pub use crate::reward_claim::Claim;

fn activity_error() -> RuleError {
    RuleError::bad_request("矢量突破赛季未开放")
}

fn entry_open(state: &mut PlayerState, package: &Package, season: &Season<'_>, now: i64) -> bool {
    season
        .stages()
        .filter_map(|(stage_id, kind)| match kind {
            StageKind::Offense(level) => Some((level, stage_id)),
            _ => None,
        })
        .min()
        .is_some_and(|(_, id)| {
            if let Some(stage) = season.original_stage(id) {
                return stage_conditions_satisfied(state, &stage.prerequisites);
            }
            unlocked_stage(state, package, id, now).is_some()
        })
}

/// 只报告首期原生玩法是否完整，不判定资源或客户端是否可用。
pub fn original_history_catalog_ready(package: &Package, id: &str) -> Option<bool> {
    (id == ORIGINAL_ACTIVITY).then(|| find_season(package, id).is_some())
}

// 即使内容包缺初代专表，首期领奖仍由专用入口报告赛季未开放。
pub fn claim_version(package: &Package, id: &str) -> Option<Version> {
    if id == ORIGINAL_ACTIVITY {
        return Some(Version::Original);
    }
    find_season(package, id).map(|season| season.version())
}

pub(crate) fn stage_belongs(package: &Package, stage: &str) -> bool {
    let (id, _) = some_or!(stage.split_once('_'), return false);
    // 缺初代专表时也不让普通开战或补关卡接管专用关卡。
    id == ORIGINAL_ACTIVITY
        || (id.ends_with("break")
            && find_season(package, id).is_some_and(|season| season.kind(stage).is_some()))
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

fn write_season(state: &mut PlayerState, season: &Season<'_>, node: Value) -> RuleResult {
    state.set_value(
        &["activity", season.version().activity_key(), season.id],
        node,
    )?;
    Ok(())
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
        return (stage.start..=stage.end).contains(&now)
            && stage_conditions_satisfied(state, &stage.prerequisites);
    }
    if package
        .stage_valid_info(id)
        .is_some_and(|row| {
            row.i64("StartTs").zip(row.i64("EndTs")).is_none_or(|(start, end)| {
                let end = if end > 0 { end } else { season.end };
                !(start..=end).contains(&now)
            })
        })
    {
        return false;
    }
    if unlocked_stage(state, package, id, now).is_none() {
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
) -> RuleResult<Vec<String>> {
    let mut unlocked = Vec::new();
    if !(season.start..=season.end).contains(&now) {
        return Ok(unlocked);
    }
    for (id, kind) in season.stages() {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path) && stage_open(state, package, season, node, id, kind, now) {
            state.seed_dungeon_stage(id)?;
            unlocked.push(id.to_owned());
        }
    }
    Ok(unlocked)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
) -> RuleResult<Season<'a>> {
    find_season(package, activity_id)
        .filter(|season| season.version() == version)
        .filter(|season| (season.start..=season.end).contains(&now))
        .filter(|season| entry_open(state, package, season, now))
        .ok_or_else(activity_error)
}

fn settle_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    season: &Season<'_>,
) -> RuleResult<Vec<String>> {
    match season.version() {
        Version::Original => crate::medal_progress::settle_ungrouped_medals(state, package, now, season.id),
        Version::V2 => crate::medal_progress::settle_medal_group(state, package, now, season.medal_group),
    }
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> RuleResult<Claim> {
    let season = find_season(package, activity_id)
        .filter(|season| (season.start..=season.reward_end).contains(&now))
        .filter(|season| entry_open(state, package, season, now))
        .ok_or_else(activity_error)?;
    let key = season.version().activity_key();
    let path = ["activity", key, season.id, "milestone", "got"];
    let points = state.get_i64_or_zero(&["activity", key, season.id, "milestone", "point"]);
    let got = claimed(state, &path)?;
    let rows = season.milestones(package)?.into_iter().map(|row| {
        (row.id, Requirement::Timed { points: row.points, since: row.available }, row.reward)
    });
    let mut claim = Request::one_or_all(milestone_id, points, now)
        .select(rows, "突破里程碑尚未达成或奖励未开放")?
        .direct(&got)?
        .grant_recorded(state, package, now, &path, got, Medals::None)?;
    if !claim.milestones.is_empty() {
        claim.medals = settle_medals(state, package, now, &season)?;
    }
    Ok(claim)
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
        for (stage, kind) in season.stages() {
            let mut rank = stage_state(state, stage);
            if !rank_passed(rank)
                && kind == StageKind::Defense
                && stat_number(node["defendStages"][stage].get("recvNormal")) != 0
            {
                rank = 3;
            }
            if let StageKind::Offense(level) = kind {
                if rank_passed(rank) && best.is_none_or(|(current, _)| level > current) {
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
