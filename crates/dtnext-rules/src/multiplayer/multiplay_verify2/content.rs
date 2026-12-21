use std::{collections::BTreeMap, sync::OnceLock};

use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::Deserialize;

use crate::RuleError;

use super::{FAMILY, ID, stage_score};

pub(super) struct Window {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) fn window(package: &Package) -> Option<Window> {
    let activity = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID)?;
    if package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, activity.i64("Type")?)? != FAMILY {
        return None;
    }
    let start = activity.i64("StartTime")?;
    let end = activity.i64("EndTime")?;
    let reward_end = activity.i64("RewardEndTime")?;
    (start < end && end <= reward_end).then_some(Window {
        start,
        end,
        reward_end,
    })
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub(super) enum Project {
    Normal,
    Football,
    Defence,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub(super) enum Difficulty {
    Training,
    Ordinary,
    Difficulty,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MapData {
    pub mode_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Mode {
    #[serde(rename = "type")]
    pub project: Project,
    pub difficulty: Difficulty,
    pub squad_max: usize,
    pub match_unlock_mode_id: Option<String>,
    pub match_unlock_param: i64,
    pub stage_id_in_mode_list: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Milestone {
    pub mile_stone_id: String,
    pub need_point_cnt: i64,
    pub reward_item: RewardBundle,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StarReward {
    pub star_num: i64,
    pub daily_mission_point: i64,
    pub rewards: Vec<RewardBundle>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StageRewards {
    pub star_reward_datas: Vec<StarReward>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Constants {
    pub milestone_id: String,
    pub max_unlock_num: usize,
    pub squad_min_num: usize,
    pub squad_max_num: usize,
    pub team_unlock_stage_id: String,
    pub team_unlock_param: i64,
    pub daily_mission_param: i64,
    pub daily_mission_reward_item: RewardBundle,
    pub dif_unlock_cond: i64,
    pub normal_great_voice_star: i64,
    pub football_great_voice_num: i64,
    pub defence_great_voice_wave: i64,
    pub defense_tra_max: i64,
    pub defense_ord_max: i64,
    pub defense_dif_max: i64,
    pub report_max_num: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Content {
    pub map_datas: BTreeMap<String, MapData>,
    pub map_type_datas: BTreeMap<String, Mode>,
    pub stage_star_reward_datas: BTreeMap<String, StageRewards>,
    pub mile_stone_list: Vec<Milestone>,
    pub const_data: Constants,
    pub report_data_list: Vec<ReportReason>,
    pub temp_char_data_list: Vec<TempCharacter>,
}

#[derive(Deserialize)]
pub(super) struct ReportReason {
    pub id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TempCharacter {
    pub char_id: String,
    pub level: i64,
    pub evolve_phase: String,
    pub main_skill_level: i64,
    pub specialize_level: i64,
    pub potential_rank: i64,
    pub favor_point: i64,
}

impl Content {
    pub(super) fn mode_score(&self, state: &mut PlayerState, mode_id: &str) -> i64 {
        self.map_type_datas
            .get(mode_id)
            .into_iter()
            .flat_map(|mode| &mode.stage_id_in_mode_list)
            .map(|stage| stage_score(state, stage))
            .fold(0, i64::saturating_add)
    }

    pub(super) fn mode_unlocked(&self, state: &mut PlayerState, mode_id: &str) -> bool {
        self.map_type_datas.get(mode_id).is_some_and(|mode| {
            mode.match_unlock_param == 0
                || mode
                    .match_unlock_mode_id
                    .as_deref()
                    .is_some_and(|previous| {
                        self.mode_score(state, previous) >= mode.match_unlock_param
                    })
        })
    }

    pub(super) fn stage_open(&self, package: &Package, stage: &str, now: i64) -> bool {
        self.map_datas.contains_key(stage)
            && package
                .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage)
                .is_some_and(|row| {
                    row.i64("StartTs").is_some_and(|start| start <= now)
                        && row.i64("EndTs").is_some_and(|end| now <= end)
                })
    }
}

pub(super) fn load() -> Result<&'static Content, RuleError> {
    static CONTENT: OnceLock<Result<Content, serde_json::Error>> = OnceLock::new();
    CONTENT
        .get_or_init(|| {
            dtnext_json::from_str(include_str!(
                "../../../../../data/multiplay-verify2/act2vmulti.json"
            ))
        })
        .as_ref()
        .map_err(|error| RuleError::internal(format!("罗德岛促融共竞内容无效：{error}")))
}
