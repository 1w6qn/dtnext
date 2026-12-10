//! 危机合约 V1/V2 的 HTTP 契约适配。

use super::battle_support::resolve_assist_snapshot;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

pub(crate) async fn get_info(
    ctx: PostContext<'_>,
    _: request::CrisisV1GetInfoRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisGetInfo {}).await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::CrisisV1BattleStartRequest,
) -> PlayerResponse {
    let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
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
    ctx.player()
        .execute(player_ops::crisis::CrisisBattleStart {
            stage_id: req.stage_id,
            rune: req.rune,
            used_assist,
            stage_type,
            start_ts: req.start_ts,
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::CrisisV1BattleFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisBattleFinish { data: req.data.unwrap_or_default() })
        .await
}

pub(crate) async fn challenge_reward_task(
    ctx: PostContext<'_>,
    req: request::CrisisV1ChallengeRewardTaskRequest,
) -> PlayerResponse {
    let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: Some(req.task_id),
            point_id: None,
            claim_all: false,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        })
        .await
}

pub(crate) async fn challenge_reward_point(
    ctx: PostContext<'_>,
    req: request::CrisisV1ChallengeRewardPointRequest,
) -> PlayerResponse {
    let Ok(legacy_point) = req.point_id.as_deref().map(str::parse::<i64>).transpose() else {
        return bad_request();
    };
    let point = match (req.point, legacy_point) {
        (Some(point), Some(legacy)) if point != legacy => return bad_request(),
        (Some(point), _) | (None, Some(point)) => point,
        (None, None) => return bad_request(),
    };
    let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: None,
            point_id: Some(point),
            claim_all: false,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        })
        .await
}

pub(crate) async fn challenge_reward_all(
    ctx: PostContext<'_>,
    req: request::CrisisV1ChallengeRewardAllRequest,
) -> PlayerResponse {
    let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: None,
            point_id: None,
            claim_all: true,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        })
        .await
}

pub(crate) async fn get_good_list(
    ctx: PostContext<'_>,
    _: request::CrisisV1GetGoodListRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisGetGoodList {}).await
}

pub(crate) async fn buy_goods(
    ctx: PostContext<'_>,
    req: request::CrisisV1BuyGoodsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisBuyGoods {
            good_id: req.good_id,
            count: req.count,
            perm: req.perm,
        })
        .await
}

pub(crate) async fn get_all_items(
    ctx: PostContext<'_>,
    _: request::CrisisV1GetAllItemsRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisGetAllItems {}).await
}

pub(crate) async fn unlock_map_rank(
    ctx: PostContext<'_>,
    req: request::CrisisV1UnlockMapRankRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisUnlockMapRank { map_id: req.map_id, level: req.level })
        .await
}

pub(crate) async fn unlock_rune(
    ctx: PostContext<'_>,
    req: request::CrisisV1UnlockRuneRequest,
) -> PlayerResponse {
    let rune_ids = match req.rune_id {
        serde_json::Value::String(id) => vec![id],
        value => {
            let Ok(ids) = serde_json::from_value::<Vec<String>>(value) else {
                return bad_request();
            };
            ids
        }
    };
    ctx.player()
        .execute(player_ops::crisis::CrisisUnlockRune {
            season_id: req.season_id,
            stage_id: req.stage_id,
            rune_ids,
        })
        .await
}

pub(crate) async fn v2_get_info(
    ctx: PostContext<'_>,
    _: request::CrisisV2GetInfoRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisV2GetInfo {}).await
}

pub(crate) async fn v2_battle_start(
    ctx: PostContext<'_>,
    req: request::CrisisV2BattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let assist =
        match resolve_assist_snapshot(&ctx.state, &ctx.uid, player.now, &req.assist_friend).await {
            Ok(assist) => assist,
            Err(response) => return response,
        };
    player
        .execute(player_ops::crisis::CrisisV2BattleStart {
            map_id: req.map_id,
            rune_slots: req.rune_slots,
            squad: req.squad,
            assist,
        })
        .await
}

pub(crate) async fn v2_battle_finish(
    ctx: PostContext<'_>,
    req: request::CrisisV2BattleFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisV2BattleFinish {
            encrypted: req.data.unwrap_or_default(),
            battle_data: req.battle_data,
        })
        .await
}

pub(crate) async fn v2_get_snapshot(
    ctx: PostContext<'_>,
    _: request::CrisisV2GetSnapshotRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisV2GetSnapshot {}).await
}

pub(crate) async fn v2_get_good_list(
    ctx: PostContext<'_>,
    _: request::CrisisV2GetGoodListRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::crisis::CrisisV2GetGoodList {}).await
}

pub(crate) async fn v2_confirm_missions(
    ctx: PostContext<'_>,
    req: request::CrisisV2GetMissionRewardsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisV2ConfirmMissions {
            map_id: req.map_id,
            missions: req.missions,
        })
        .await
}

pub(crate) async fn v2_buy_good(
    ctx: PostContext<'_>,
    req: request::CrisisV2BuyGoodRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::crisis::CrisisV2BuyGood {
            good_id: req.good_id,
            count: req.count,
            perm: req.perm,
        })
        .await
}

const CRISIS_V1_PERMANENT_STAGE_TYPE: i64 = 1;

fn crisis_v1_stage_type(value: &serde_json::Value) -> Result<Option<i64>, ()> {
    let kind = match value.as_str() {
        Some("TEMPORARY" | "0") => Some(0),
        Some("PERMANENT" | "1") => Some(1),
        Some("TRAINING" | "2") => Some(2),
        _ if value.is_null() => return Ok(None),
        _ => value.as_i64().filter(|kind| (0..=2).contains(kind)),
    };
    kind.map(Some).ok_or(())
}
