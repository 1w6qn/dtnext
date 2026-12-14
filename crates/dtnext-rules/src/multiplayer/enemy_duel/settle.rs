use std::collections::{BTreeSet, HashSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;

use super::{wire_bool, Activity, Mode, ModeKind, EXT, TYPE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Choice {
    Skip,
    Normal,
    AllIn,
}

impl Choice {
    fn parse(value: &Value) -> Option<Self> {
        match value.as_i64()? {
            0 => Some(Self::Skip),
            1 => Some(Self::Normal),
            2 => Some(Self::AllIn),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rank {
    id: String,
    rank: i64,
    score: i64,
    is_player: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    player_brief: Option<Value>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct ResultData {
    ranks: Vec<Rank>,
    choices: Vec<Choice>,
    rounds: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    round_indices: Vec<usize>,
    correct: i64,
    forced_all_in_win: bool,
    all_in_eliminated: bool,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChoiceCount {
    skip: i64,
    normal: i64,
    all_in: i64,
}

impl ResultData {
    fn count_choices(&self) -> ChoiceCount {
        let mut count = ChoiceCount::default();
        for choice in &self.choices {
            match choice {
                Choice::Skip => count.skip += 1,
                Choice::Normal => count.normal += 1,
                Choice::AllIn => count.all_in += 1,
            }
        }
        count
    }
}

fn number(row: &Value, key: &str) -> Result<i64, RuleError> {
    row.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(invalid_result)
}

fn invalid_result() -> RuleError {
    RuleError::bad_request("争锋频道结算数据无效")
}

fn integer_multiplier(row: Record<'_>, field: &str) -> Result<i64, RuleError> {
    row.f32(field)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| (f64::from(value) * 1000.0).round() as i64)
        .ok_or_else(|| RuleError::internal("争锋频道缺少贡献积分倍率"))
}

fn assign_ranks(ranks: &mut [Rank]) {
    ranks.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
    let mut previous = None;
    let mut rank = 0;
    for (i, entry) in ranks.iter_mut().enumerate() {
        if previous != Some(entry.score) {
            rank = i as i64 + 1;
            previous = Some(entry.score);
        }
        entry.rank = rank;
    }
}

fn settled_money(before: i64, stake: i64, multiplier: i64, won: bool, max: i64) -> i64 {
    if won {
        before
            .saturating_add(stake.saturating_mul(multiplier))
            .min(max)
    } else {
        before.saturating_sub(stake).max(0)
    }
}

pub(super) fn single_result(mode: &Mode, uid: &str, args: &Value) -> Result<ResultData, RuleError> {
    let rounds = args
        .pointer("/settle/roundList")
        .and_then(Value::as_array)
        .ok_or_else(invalid_result)?;
    let rank_list = args
        .pointer("/settle/rankList")
        .and_then(Value::as_array)
        .ok_or_else(invalid_result)?;
    if rounds.len() > mode.max_rounds as usize || rank_list.len() > mode.max_players as usize {
        return Err(invalid_result());
    }
    let mut money = mode.start_score;
    let mut choices = Vec::with_capacity(rounds.len());
    let mut correct = 0;
    let mut forced_all_in_win = false;
    let mut all_in_eliminated = false;
    for (i, round) in rounds.iter().enumerate() {
        if money == 0 {
            return Err(invalid_result());
        }
        let side = number(round, "side")?;
        let after = number(round, "money")?;
        let won = round.get("bingo").is_some_and(wire_bool);
        if matches!(side, 0 | 3) {
            if after != money || !mode.can_skip[i] {
                return Err(invalid_result());
            }
            choices.push(Choice::Skip);
            continue;
        }
        if !matches!(side, 1 | 2) {
            return Err(invalid_result());
        }
        let stake = mode.bet_scores[i];
        let normal = stake <= money
            && settled_money(money, stake, mode.normal_multiplier, won, mode.max_score) == after;
        let all_in_score = if won {
            settled_money(money, stake, mode.all_in_multiplier, true, mode.max_score)
        } else {
            0
        };
        let all_in = (mode.can_all_in[i] || money <= stake) && all_in_score == after;
        match (normal, all_in, round.get("choice").and_then(Value::as_i64)) {
            (false, false, _) => return Err(invalid_result()),
            (_, true, Some(2)) | (false, true, _) => {
                forced_all_in_win |= won && money < stake;
                all_in_eliminated |= after == 0;
                choices.push(Choice::AllIn);
            }
            _ => choices.push(Choice::Normal),
        }
        correct += i64::from(won);
        money = after;
    }

    let npc_ids: BTreeSet<_> = mode.npc_ids.iter().map(String::as_str).collect();
    let mut ranks = Vec::with_capacity(rank_list.len().max(1));
    let mut seen = HashSet::new();
    let mut self_seen = false;
    for entry in rank_list {
        let reported_id = entry
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(invalid_result)?;
        let own = entry.get("isPlayer").is_some_and(wire_bool);
        let score = number(entry, "money")?;
        if !(0..=mode.max_score).contains(&score) || !seen.insert(reported_id) {
            return Err(invalid_result());
        }
        if own {
            if self_seen || score != money {
                return Err(invalid_result());
            }
            self_seen = true;
        } else if !npc_ids.contains(reported_id) {
            return Err(invalid_result());
        }
        ranks.push(Rank {
            id: if own {
                uid.to_owned()
            } else {
                reported_id.to_owned()
            },
            rank: 0,
            score,
            is_player: i64::from(own),
            player_brief: None,
        });
    }
    if !self_seen && !ranks.is_empty() {
        return Err(invalid_result());
    }
    if !self_seen {
        ranks.push(Rank {
            id: uid.to_owned(),
            rank: 0,
            score: money,
            is_player: 1,
            player_brief: None,
        });
    }
    assign_ranks(&mut ranks);
    Ok(ResultData {
        ranks,
        choices,
        rounds: rounds.len() as i64,
        round_indices: Vec::new(),
        correct,
        forced_all_in_win,
        all_in_eliminated,
    })
}

pub(super) fn multi_result(mode: &Mode, uid: &str, args: &Value) -> Result<ResultData, RuleError> {
    let list = args
        .get("rankList")
        .and_then(Value::as_array)
        .ok_or_else(invalid_result)?;
    let rounds = number(args, "round")?;
    let correct = number(args, "correct")?;
    if rounds < 0
        || rounds > mode.max_rounds
        || !(0..=rounds).contains(&correct)
        || list.is_empty()
        || list.len() > mode.max_players as usize
    {
        return Err(invalid_result());
    }
    let round_indices = match args.get("roundIndices") {
        Some(indices) => {
            let indices: Vec<usize> =
                serde_json::from_value(indices.clone()).map_err(|_| invalid_result())?;
            if indices.len() != rounds as usize
                || indices.last().is_some_and(|&i| i >= mode.max_rounds as usize)
                || indices.windows(2).any(|w| w[0] >= w[1])
            {
                return Err(invalid_result());
            }
            indices
        }
        None => Vec::new(),
    };
    let mut ids = HashSet::new();
    let mut ranks = Vec::with_capacity(list.len());
    let maximum = match mode.kind {
        ModeKind::Operation => mode.max_score,
        ModeKind::Stand => mode.max_rounds,
    };
    for entry in list {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid_result)?;
        let rank = number(entry, "rank")?;
        let score = number(entry, "score")?;
        if !ids.insert(id)
            || !(1..=list.len() as i64).contains(&rank)
            || !(0..=maximum).contains(&score)
        {
            return Err(invalid_result());
        }
        ranks.push(Rank {
            id: id.to_owned(),
            rank,
            score,
            is_player: i64::from(id == uid || entry.get("isPlayer").is_some_and(wire_bool)),
            player_brief: entry.get("playerBrief").filter(|v| v.is_object()).cloned(),
        });
    }
    if !ids.contains(uid) {
        return Err(invalid_result());
    }
    ranks.sort_by(|a, b| (a.rank, &a.id).cmp(&(b.rank, &b.id)));
    let choices = match mode.kind {
        ModeKind::Operation => {
            let choices = args
                .get("choices")
                .and_then(Value::as_array)
                .ok_or_else(invalid_result)?;
            if choices.len() != rounds as usize {
                return Err(invalid_result());
            }
            choices
                .iter()
                .map(|choice| Choice::parse(choice).ok_or_else(invalid_result))
                .collect::<Result<Vec<_>, _>>()?
        }
        ModeKind::Stand => Vec::new(),
    };
    Ok(ResultData {
        ranks,
        choices,
        rounds,
        round_indices,
        correct,
        forced_all_in_win: args.get("forcedAllInWin").is_some_and(wire_bool),
        all_in_eliminated: args.get("allInEliminated").is_some_and(wire_bool),
    })
}

fn contribution(
    activity: Activity<'_>,
    mode: &Mode,
    result: &ResultData,
) -> Result<i64, RuleError> {
    let scores = activity
        .basic_scores()
        .filter(|scores| !scores.is_empty())
        .ok_or_else(|| RuleError::internal("争锋频道缺少基础贡献积分"))?;
    let base = |i: usize| {
        let index = result.round_indices.get(i).copied().unwrap_or(i);
        scores[index.min(scores.len() - 1)]
    };
    let constants = activity.constants;
    let score: i64 = match mode.kind {
        ModeKind::Operation => {
            let skip = integer_multiplier(constants, "ModeOperationSkipParam")?;
            let normal = integer_multiplier(constants, "ModeOperationBetParam")?;
            let all_in = integer_multiplier(constants, "ModeOperationAllinParam")?;
            result
                .choices
                .iter()
                .enumerate()
                .map(|(i, choice)| {
                    base(i)
                        * match choice {
                            Choice::Skip => skip,
                            Choice::Normal => normal,
                            Choice::AllIn => all_in,
                        }
                })
                .sum()
        }
        ModeKind::Stand => {
            let multiplier = integer_multiplier(constants, "ModeStandAllinParam")?;
            (0..result.rounds as usize)
                .map(|i| base(i) * multiplier)
                .sum()
        }
    };
    Ok(score / 1000)
}

fn comment(
    activity: Activity<'_>,
    mode: &Mode,
    own: &Rank,
    progress: &ResultData,
    high_score: bool,
) -> String {
    if progress.rounds == 0 {
        return String::new();
    }
    activity
        .comments(mode.kind)
        .filter_map(|row| {
            let target = row
                .list("Param")
                .and_then(|param| param.str(0))
                .and_then(|value| value.parse::<i64>().ok());
            let matches = match row.str("Template")? {
                "act1enemyduelCommentRank" => target == Some(own.rank),
                "act1enemyduelCommentNewRecord" => high_score,
                "act1enemyduelCommentPass" => target.is_some_and(|n| progress.correct >= n),
                "act1enemyduelCommentScoreGT" => target.is_some_and(|n| own.score > n),
                "act1enemyduelCommentScoreLE" => target.is_some_and(|n| own.score <= n),
                "act1enemyduelCommentNoChoice" => match target {
                    Some(0) => progress.correct == 0,
                    Some(1) => progress.forced_all_in_win,
                    _ => false,
                },
                "act1enemyduelCommentMultiChoice" => progress.all_in_eliminated,
                _ => false,
            };
            matches
                .then(|| Some((row.i64("Priority")?, row.str("CommentId")?)))
                .flatten()
        })
        .min()
        .map(|(_, id)| id.to_owned())
        .unwrap_or_default()
}

pub(super) fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: Activity<'_>,
    mode: &Mode,
    progress: &ResultData,
    uid: &str,
) -> Result<Value, RuleError> {
    let own = progress
        .ranks
        .iter()
        .find(|rank| rank.id == uid)
        .ok_or_else(invalid_result)?;
    let score_path = [
        "activity",
        TYPE,
        activity.id,
        "modeInfo",
        &mode.mode_id,
        "highScore",
    ];
    let previous = state.get_i64(&score_path).unwrap_or(0);
    let (score, improved) = match mode.kind {
        ModeKind::Operation => (own.score, own.score > previous),
        ModeKind::Stand => (own.rank, previous == 0 || own.rank < previous),
    };
    let is_high_score = improved && !mode.is_room && progress.rounds > 0;
    let ranked = progress.rounds > 0 && progress.ranks.len() > 1;
    let extra = if ranked && mode.is_multi_player && !mode.is_room {
        activity.bonus(mode, own.rank)
    } else {
        0
    };
    let bp = contribution(activity, mode, progress)?.saturating_add(extra);
    let target = activity
        .constants
        .i64("DailyMissionParam")
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal("争锋频道缺少每日活跃目标"))?;
    let daily_reward = activity
        .constants
        .table("DailyMissionReward")
        .and_then(|reward| reward.i64("Count"))
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal("争锋频道缺少每日活跃奖励"))?;
    let daily_path = ["activity", TYPE, activity.id, "dailyMission"];
    let old_daily = state.get(&daily_path).unwrap_or(Value::Null);
    let previous_process = old_daily
        .get("process")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, target);
    let claimed = old_daily.get("state").is_some_and(wire_bool);
    let daily_add = if claimed {
        0
    } else {
        bp.min(target - previous_process)
    };
    let process = previous_process + daily_add;
    let earned_daily = !claimed && process >= target;
    let reward = if earned_daily { daily_reward } else { 0 };
    let max_points = activity
        .milestones(package)
        .ok_or_else(|| RuleError::internal("争锋频道缺少计划奖励配置"))?
        .into_iter()
        .filter(|row| row.available_at <= now)
        .map(|row| row.points)
        .max()
        .unwrap_or(0);
    let point_path = ["activity", TYPE, activity.id, "milestone", "point"];
    let prev_point = state.get_i64(&point_path).unwrap_or(0);
    let gained = bp
        .saturating_add(reward)
        .min(max_points.saturating_sub(prev_point).max(0));

    if is_high_score {
        state.set_i64(&score_path, score)?;
    }
    if gained > 0 {
        state.set_i64(&point_path, prev_point + gained)?;
    }
    if daily_add > 0 || earned_daily {
        state.set_value(
            &daily_path,
            json!({"process":process,"state":i64::from(claimed || earned_daily)}),
        )?;
    }
    if !mode.is_multi_player && progress.rounds > 0 {
        for (id, _) in activity
            .modes()
            .filter(|(_, row)| row.str("PreposedMode") == Some(mode.mode_id.as_str()))
        {
            let path = ["activity", TYPE, activity.id, "modeInfo", id, "isUnlock"];
            if !state.get(&path).as_ref().is_some_and(super::wire_bool) {
                state.set_value(&path, json!(true))?;
                crate::system_push::enqueue(state, "enemyDuelUnlockMode",
                    json!({"actId":activity.id,"modeId":id}))?;
            }
        }
    }
    if ranked {
        let rank = own.rank.to_string();
        let path = [EXT, activity.id, "rankCounts", &rank];
        let count = ext_get_i64(state, &path).unwrap_or(0).saturating_add(1);
        ext_set_i64(state, &path, count)?;
        crate::system_push::settle_activity_medals(state, package, now, activity.id)?;
    }

    Ok(json!({
        "result":0,"apFailReturn":0,"itemReturn":[],"rewards":[],"unusualRewards":[],
        "overrideRewards":[],"additionalRewards":[],"diamondMaterialRewards":[],"furnitureRewards":[],
        "goldScale":0.0,"expScale":0.0,"firstRewards":[],"unlockStages":[],"pryResult":[],"alert":[],
        "suggestFriend":false,"extra":null,
        "choiceCnt":progress.count_choices(),"commentId":comment(activity, mode, own, progress, is_high_score),
        "isHighScore":is_high_score,"rankList":progress.ranks,"dailyMission":{"add":daily_add,"reward":reward},"bp":bp
    }))
}

pub(super) fn rank_progress(state: &mut PlayerState, id: &str, limit: i64) -> Option<i64> {
    if limit < 1 {
        return None;
    }
    let keys = state.object_keys(&[crate::ext::EXT, EXT, id, "rankCounts"])?;
    if keys.is_empty() {
        return None;
    }
    Some(
        keys.iter()
            .filter(|key| key.parse::<i64>().is_ok_and(|rank| rank <= limit))
            .map(|rank| ext_get_i64(state, &[EXT, id, "rankCounts", rank]).unwrap_or(0))
            .fold(0i64, i64::saturating_add),
    )
}
