use dtnext_data::record::{key_values, strings};
use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_rules_core::reward::{item_type_name, RewardBundle};
use serde::{Deserialize, Serialize};


pub(super) const TYPE: &str = "ENEMY_DUEL";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeKind {
    Operation,
    Stand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub activity_id: String,
    pub mode_id: String,
    pub stage_id: String,
    pub stage_windows: Vec<StageWindow>,
    pub stage_selected_at: i64,
    pub stage_seconds: i64,
    pub kind: ModeKind,
    pub is_multi_player: bool,
    pub is_room: bool,
    pub max_players: i64,
    pub min_room_players: i64,
    pub max_rounds: i64,
    pub entry_seconds: i64,
    pub select_seconds: i64,
    pub round_select_seconds: Vec<i64>,
    pub select_final_seconds: i64,
    pub battle_seconds: i64,
    pub settle_seconds: i64,
    pub rank_seconds: i64,
    pub match_seconds: i64,
    pub loading_seconds: i64,
    pub room_seconds: i64,
    pub reconnect_seconds: i64,
    pub room_reconnect_seconds: i64,
    pub room_reserve_seconds: i64,
    pub room_finish_wait_seconds: i64,
    pub room_restart_wait_seconds: i64,
    pub min_bet_millis: i64,
    pub chat_cooldown_millis: i64,
    pub start_score: i64,
    pub max_score: i64,
    pub shield_rounds: i64,
    pub normal_multiplier: i64,
    pub all_in_multiplier: i64,
    pub bet_scores: Vec<i64>,
    pub can_skip: Vec<bool>,
    pub can_all_in: Vec<bool>,
    pub npc_ids: Vec<String>,
    pub emoticon_themes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageWindow {
    pub stage_id: String,
    start: i64,
    end: i64,
}

impl Mode {
    pub fn stage_at(&self, now: i64) -> Option<&str> {
        active_stage(&self.stage_windows, now)
    }
}

pub(super) struct Milestone {
    pub id: String,
    pub order: i64,
    pub points: i64,
    pub available_at: i64,
    pub reward: RewardBundle,
}

#[derive(Clone, Copy)]
pub(super) struct Activity<'a> {
    pub package: &'a Package,
    pub id: &'a str,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub row: Record<'a>,
    pub constants: Record<'a>,
}

pub(super) fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|root| root.table("Activity"))
        .into_iter()
        .flat_map(|row| key_values(row.list("TypeActEnemyDuelData")))
}

pub(super) fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let row = package.record(TABLE, "BasicInfo", id)?;
    (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?)? == TYPE).then_some(row)
}

pub(super) fn load<'a>(package: &'a Package, id: &str) -> Option<Activity<'a>> {
    let basic = basic(package, id)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    if start <= 0 || start > end || end > reward_end {
        return None;
    }
    let (id, row) = details(package).find(|(key, _)| *key == id)?;
    Some(Activity {
        package,
        id,
        start,
        end,
        reward_end,
        row,
        constants: row.table("ConstData")?,
    })
}

fn milliseconds(row: Record<'_>, field: &str) -> Option<i64> {
    let value = row.f32(field)?;
    (value.is_finite() && value >= 0.0).then(|| (f64::from(value) * 1000.0).round() as i64)
}

fn seconds(row: Record<'_>, field: &str) -> Option<i64> {
    milliseconds(row, field).map(|value| value.saturating_add(999) / 1000)
}

pub(super) fn active_stage(windows: &[StageWindow], now: i64) -> Option<&str> {
    let mut active = windows.iter().filter(|w| (w.start..=w.end).contains(&now));
    let stage = active.next()?;
    active.next().is_none().then_some(stage.stage_id.as_str())
}

impl<'a> Activity<'a> {
    pub fn modes(self) -> impl Iterator<Item = (&'a str, Record<'a>)> {
        key_values(self.row.list("ModeData"))
    }

    pub fn mode(self, id: &str) -> Option<Record<'a>> {
        self.modes()
            .find_map(|(key, row)| (key == id).then_some(row))
    }

    pub fn stage_windows(self, row: Record<'a>) -> Option<Vec<StageWindow>> {
        let start = row.i64("StartTs").unwrap_or(self.start).max(self.start);
        let end = row.i64("EndTs").unwrap_or(self.end).min(self.end);
        strings(row.list("StageIds"))
            .map(|id| {
                let time = self.package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, id)?;
                Some(StageWindow {
                    stage_id: id.to_owned(),
                    start: time.i64("StartTs")?.max(start),
                    end: time.i64("EndTs")?.min(end),
                })
            })
            .collect()
    }

    pub fn mode_data(self, id: &str, now: i64) -> Option<Mode> {
        let row = self.mode(id)?;
        let constants = self.constants;
        let stage_windows = self.stage_windows(row)?;
        let stage_id = active_stage(&stage_windows, now.min(self.end))?.to_owned();
        let is_multi_player = row.bool("IsMultiPlayer").unwrap_or(false);
        let kind = match row.i64("ModeType").unwrap_or(0) {
            0 => ModeKind::Operation,
            1 => ModeKind::Stand,
            _ => return None,
        };
        let (max_rounds, select_seconds, select_final_seconds, rank_seconds) = match kind {
            ModeKind::Operation => (
                constants.i64("ModeOperationRoundNumber")?,
                constants.i64(if is_multi_player {
                    "ModeOperationSelectTime"
                } else {
                    "ModeSoloOperationSelectTime"
                })?,
                constants.i64("ModeOperationSelectTimeLast")?,
                constants.i64(if is_multi_player {
                    "ModeOperationRankTime"
                } else {
                    "ModeSoloOperationRankTime"
                })?,
            ),
            ModeKind::Stand => (
                constants.i64("ModeStandRoundNumber")?,
                constants.i64("ModeStandSelectTime")?,
                constants.i64("ModeStandSelectTimeLast")?,
                constants.i64("ModeStandRankTime")?,
            ),
        };
        let mut rounds: Vec<_> = key_values(self.row.list("RoundData"))
            .filter(|(_, rule)| rule.str("ModeId") == Some(id))
            .filter_map(|(_, rule)| Some((rule.i64("Round")?, rule)))
            .collect();
        rounds.sort_by_key(|(round, _)| *round);
        let max_players = row.i64("MaxPlayer")?;
        let start_score = constants.i64("ModeOperationInitialScore")?;
        let max_score = constants.i64("ModeOperationMaxScore")?;
        if !(2..=30).contains(&max_players)
            || !(1..=255).contains(&max_rounds)
            || start_score <= 0
            || max_score < start_score
            || rounds.is_empty()
            || rounds
                .iter()
                .enumerate()
                .any(|(index, (round, _))| *round != index as i64 + 1)
            || (kind == ModeKind::Operation && rounds.len() != max_rounds as usize)
        {
            return None;
        }
        let mut npc_ids: Vec<_> = key_values(self.row.list("NpcData"))
            .map(|(key, _)| key.to_owned())
            .collect();
        npc_ids.sort_unstable();
        Some(Mode {
            activity_id: self.id.to_owned(),
            mode_id: id.to_owned(),
            stage_id,
            stage_windows,
            stage_selected_at: now.min(self.end),
            stage_seconds: seconds(constants, "StageTimeMax").filter(|&n| n > 0)?,
            kind,
            is_multi_player,
            is_room: row.bool("IsRoom").unwrap_or(false),
            max_players,
            min_room_players: constants.i64("MinRoomNum")?,
            max_rounds,
            entry_seconds: constants
                .i64("TimeBeforeSelectAfterRoundBegin")
                .unwrap_or(0),
            select_seconds,
            round_select_seconds: rounds
                .iter()
                .map(|(_, r)| r.i64("GuessTime").unwrap_or(0))
                .collect(),
            select_final_seconds,
            battle_seconds: constants.i64("BattlePhaseTimeMax")?,
            settle_seconds: constants.i64("BattleFinishToSettleTimeMax")?,
            rank_seconds,
            match_seconds: seconds(constants, "MaxMatchTime")?,
            loading_seconds: seconds(constants, "MaxLoadingTime")?,
            room_seconds: seconds(constants, "MaxRoomTime")?,
            reconnect_seconds: seconds(constants, "MaxRetryTimeInBattle")?,
            room_reconnect_seconds: seconds(constants, "MaxRetryTimeInTeamRoom")?,
            room_reserve_seconds: seconds(constants, "RoomReserveTime")?,
            room_finish_wait_seconds: constants.i64("RoomFinishWaitingTime")?,
            room_restart_wait_seconds: constants.i64("RoomMasterRestartWaitingTime")?,
            min_bet_millis: milliseconds(constants, "MinBetCd")?,
            chat_cooldown_millis: milliseconds(constants, "ChatCd")?,
            start_score,
            max_score,
            shield_rounds: constants.i64("ModeStandShieldTurn")?,
            normal_multiplier: constants.i64("ModeOperationRewardMultiplier")?,
            all_in_multiplier: constants.i64("ModeOperationRewardMultiplierAllin")?,
            bet_scores: rounds
                .iter()
                .map(|(_, r)| r.i64("RoundScore").unwrap_or(0))
                .collect(),
            can_skip: rounds
                .iter()
                .map(|(_, r)| r.bool("CanSkip").unwrap_or(false))
                .collect(),
            can_all_in: rounds
                .iter()
                .map(|(_, r)| r.bool("CanAllIn").unwrap_or(false))
                .collect(),
            npc_ids,
            emoticon_themes: strings(self.row.list("EnabledEmoticonThemeIdList"))
                .map(str::to_owned)
                .collect(),
        })
    }

    pub fn milestones(self, package: &Package) -> Option<Vec<Milestone>> {
        let list = self.row.list("MilestoneList")?;
        let rows: Option<Vec<_>> = (0..list.len())
            .map(|i| {
                let row = list.table(i)?;
                let reward = row.table("Reward")?;
                let id = reward.str("Id")?;
                let count = reward.i64("Count")?;
                if id.is_empty() || count <= 0 {
                    return None;
                }
                Some(Milestone {
                    id: row.str("MilestoneId")?.to_owned(),
                    order: row.i64("OrderId")?,
                    points: row.i64("TokenNum")?,
                    available_at: row.i64("AvailTime").unwrap_or(self.start),
                    reward: RewardBundle::new(
                        id.to_owned(),
                        count,
                        item_type_name(package, reward.i64("Type")?),
                    ),
                })
            })
            .collect();
        rows.map(|mut rows| {
            rows.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
            rows
        })
    }

    pub fn basic_scores(self) -> Option<Vec<i64>> {
        let list = self.row.list("BasicScores")?;
        (0..list.len()).map(|i| list.i64(i)).collect()
    }

    pub fn bonus(self, mode: &Mode, rank: i64) -> i64 {
        key_values(self.row.list("ExtraScoreData"))
            .find_map(|(id, row)| (id == mode.mode_id).then_some(row))
            .into_iter()
            .flat_map(|row| row.records("Data"))
            .filter_map(|row| {
                let range = row.i64("RankMin")?..=row.i64("RankMax")?;
                range.contains(&rank).then(|| row.i64("TokenNum")).flatten()
            })
            .max()
            .unwrap_or(0)
    }

    pub fn comments(self, kind: ModeKind) -> impl Iterator<Item = Record<'a>> {
        let category = match kind {
            ModeKind::Operation => "OPERATION",
            ModeKind::Stand => "STAND",
        };
        self.row.records("CommentData")
            .filter(move |row| row.str("Key") == Some(category))
            .flat_map(|row| key_values(row.list("Value")).map(|(_, comment)| comment))
    }
}
