use super::*;
use crate::bindings::PlayerResponse;
use dtnext_rules::crisis::{StageKind, V1Claim};
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    crisis => [player_ops::crisis] {
        get_info(_) => player_ops::crisis::GetInfo {};
        battle_start(req) prepare {
            let Some(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
            // 带 seed 的原生开战先在客户端验签。没有签名服务时不可创建无法结算的凭证。
            if req.seed.is_some() {
                return service_unavailable();
            }

            let used_assist = match &req.assist_friend {
                serde_json::Value::Null => false,
                serde_json::Value::String(id) => !id.is_empty(),
                _ => true,
            };
        } => player_ops::crisis::BattleStart {
            stage_id: req.stage_id,
            rune: req.rune,
            used_assist,
            stage_type,
            start_ts: req.start_ts,
        };
        battle_finish(req) =>
            player_ops::crisis::BattleFinish { data: req.data.unwrap_or_default() };
        challenge_reward_task(req) prepare {
            let Some(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::ChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            stage_type,
            claim: V1Claim::Task(req.task_id),
        };
        challenge_reward_point(req) prepare {
            let Some(point) = challenge_point(req.point, req.point_id.as_deref()) else {
                return bad_request();
            };
            let Some(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::ChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            stage_type,
            claim: V1Claim::Point(point),
        };
        challenge_reward_all(req) prepare {
            let Some(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::ChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            stage_type,
            claim: V1Claim::All,
        };
        unlock_rune(req) prepare {
            let rune_ids = match req.rune_id {
                serde_json::Value::String(id) => vec![id],
                value => {
                    let Ok(ids) = serde_json::from_value::<Vec<String>>(value) else {
                        return bad_request();
                    };
                    ids
                }
            };
        } => player_ops::crisis::UnlockRune {
            season_id: req.season_id,
            stage_id: req.stage_id,
            rune_ids,
        };
        v2_battle_start(req, execute_with_assist(assist)) =>
            player_ops::crisis::V2BattleStart {
                map_id: req.map_id,
                rune_slots: req.rune_slots,
                squad: req.squad,
                assist,
            };
        v2_battle_finish(req) =>
            player_ops::crisis::V2BattleFinish {
                encrypted: req.data.unwrap_or_default(),
                battle_data: req.battle_data,
            };
    };
}

fn challenge_point(point: Option<i64>, point_id: Option<&str>) -> Option<i64> {
    let legacy = point_id.map(str::parse::<i64>).transpose().ok()?;
    match (point, legacy) {
        (Some(value), Some(id)) if value != id => None,
        _ => point.or(legacy),
    }
}

fn crisis_v1_stage_type(value: &serde_json::Value) -> Option<StageKind> {
    match value.as_str() {
        Some("TEMPORARY" | "0") => Some(StageKind::Temporary),
        Some("PERMANENT" | "1") => Some(StageKind::Permanent),
        Some("TRAINING" | "2") => Some(StageKind::Training),
        _ if value.is_null() => Some(StageKind::Permanent),
        _ => StageKind::try_from(value.as_i64()?).ok(),
    }
}
