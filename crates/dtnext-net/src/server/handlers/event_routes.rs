use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::backflow::NativeRewardClaim;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::activity::Act5D1Action;

pub(crate) async fn default_activity_shop_info(
    ctx: PostContext<'_>,
    req: request::ActivityGetShopListRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::DefaultActivityShopInfo { activity_id: req.activity_id })
        .await
}

pub(crate) async fn default_activity_exchange_shop(
    ctx: PostContext<'_>,
    req: request::ActivityFirstExchangeShopRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::DefaultActivityExchangeShop {
            activity_id: req.activity_id,
            good_id: req.good_id,
            count: req.count,
        })
        .await
}

pub(crate) async fn type_act9d0_read_news(
    ctx: PostContext<'_>,
    req: request::Act9D0ReadNewsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act9D0ReadNews {
            activity_id: req.activity_id,
            news_ids: req.news_ids,
        })
        .await
}

pub(crate) async fn act5d0_get_reward(
    ctx: PostContext<'_>,
    req: request::Act5D0MileStoneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act5D0ClaimReward {
            activity_id: req.activity_id,
            reward_id: req.reward_id,
        })
        .await
}

pub(crate) async fn act5d1_get_info(
    ctx: PostContext<'_>,
    req: request::Act5D1GetDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act5D1 {
            action: Act5D1Action::GetInfo {
                activity_id: req.activity_id,
                keys: req.keys.unwrap_or_default(),
            },
        })
        .await
}

pub(crate) async fn act5d1_get_goods_list(
    ctx: PostContext<'_>,
    req: request::Act5D1GetGoodsListRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act5D1 {
            action: Act5D1Action::GetGoodsList { activity_id: req.activity_id },
        })
        .await
}

pub(crate) async fn act5d1_buy_rune(
    ctx: PostContext<'_>,
    req: request::Act5D1BuyRuneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act5D1 {
            action: Act5D1Action::BuyRune {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                rune_id: req.rune_id,
            },
        })
        .await
}

pub(crate) async fn act5d1_buy_goods(
    ctx: PostContext<'_>,
    req: request::Act5D1BuyGoodsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::Act5D1 {
            action: Act5D1Action::BuyGoods {
                activity_id: req.activity_id,
                good_id: req.good_id,
                count: req.count,
            },
        })
        .await
}

pub(crate) async fn act36side_confirm_dex_nav_reward(
    ctx: PostContext<'_>,
    req: request::FoodHandbookClaimCollectRewardRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::side_story::Act36SideClaim { activity_id: req.activity_id }).await
}

pub(crate) async fn act55side_settle_game(
    ctx: PostContext<'_>,
    req: request::Act55SideSettleGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::side_story::Act55SideSettleGame {
            activity_id: req.activity_id,
            newspaper_id: req.newspaper_id,
            cards: req.card_list,
        })
        .await
}

pub(crate) async fn user_check_in(ctx: PostContext<'_>, _: request::CheckInRequest) -> PlayerResponse {
    ctx.player().execute(player_ops::activity::CheckIn {}).await
}

pub(crate) async fn user_recv_long_term_check_in_reward(
    ctx: PostContext<'_>,
    req: request::ReceiveLongTermCheckInRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::UserRecvLongTermCheckInReward { group_id: req.group_id })
        .await
}

pub(crate) async fn activity_get_chain_log_in_reward(
    ctx: PostContext<'_>,
    req: request::GetChainLogInRewardRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::activity::ActivityChainLogInReward { index: req.index }).await
}

pub(crate) async fn activity_get_chain_log_in_final_rewards(
    ctx: PostContext<'_>,
    _: request::GetChainLogInFinalRewardsRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::activity::ActivityChainLogInFinalRewards {}).await
}

pub(crate) async fn backflow_v2_get_show_detail(
    ctx: PostContext<'_>,
    req: request::BackflowV2GetShowDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::BackflowV2ShopPreview { shop_ids: req.shop_id_list })
        .await
}

pub(crate) async fn backflow_v2_get_disposable_reward(
    ctx: PostContext<'_>,
    _: request::BackflowV2GetDisposableRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Welcome })
        .await
}

pub(crate) async fn backflow_v2_get_sign_in_reward(
    ctx: PostContext<'_>,
    req: request::BackflowV2GetSignInRewardRequest,
) -> PlayerResponse {
    if req.index < 0 {
        return bad_request();
    }
    ctx.player()
        .execute(player_ops::activity::BackflowNativeReward {
            action: NativeRewardClaim::SignIn(req.index),
        })
        .await
}

pub(crate) async fn backflow_v2_get_mission_reward(
    ctx: PostContext<'_>,
    req: request::BackflowV2GetMissionRewardRequest,
) -> PlayerResponse {
    if req.group_id.trim().is_empty() {
        return bad_request();
    }
    ctx.player()
        .execute(player_ops::activity::BackflowNativeReward {
            action: NativeRewardClaim::MissionGroup(req.group_id),
        })
        .await
}

pub(crate) async fn backflow_v2_auto_get_reward(
    ctx: PostContext<'_>,
    _: request::BackflowV2AutoGetRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::AllMissions })
        .await
}

pub(crate) async fn backflow_v2_get_point_reward(
    ctx: PostContext<'_>,
    _: request::BackflowV2GetPointRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Points })
        .await
}

pub(crate) async fn backflow_claim(
    ctx: PostContext<'_>,
    req: request::BackflowClaimRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::BackflowClaim {
            kind: req.kind.to_owned(),
            id: req.id,
            index: req.index,
        })
        .await
}

pub(crate) async fn activity_get_open_server_check_in_reward(
    ctx: PostContext<'_>,
    req: request::GetOpenServerCheckInRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::ActivityOpenServerCheckInReward { index: req.index })
        .await
}

pub(crate) async fn checkin(ctx: PostContext<'_>, req: serde_json::Value) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::ActivityCheckin { path: ctx.endpoint.path.to_owned(), body: req })
        .await
}

pub(crate) async fn float_parade_raffle(
    ctx: PostContext<'_>,
    req: request::ActivityFloatParadeRaffleRequest,
) -> PlayerResponse {
    checkin(ctx, serde_json::json!({"activityId": req.activity_id, "strategy": req.strategy})).await
}

pub(crate) async fn year5_general_inf_reward(
    ctx: PostContext<'_>,
    req: request::Act1MainSSGetInfRewardRequest,
) -> PlayerResponse {
    checkin(ctx, serde_json::json!({"activityId": req.activity_id, "rewardCount": req.reward_count}))
        .await
}

pub(crate) async fn template_trap_set_trap_squad(
    ctx: PostContext<'_>,
    req: request::SetTemplateTrapRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::TemplateTrapSetSquad {
            trap_domain_id: req.trap_domain_id,
            trap_squad: req.trap_squad,
        })
        .await
}

pub(crate) async fn performance_story_start_story(
    ctx: PostContext<'_>,
    req: request::PerformanceStoryRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::activity::PerformanceStoryStart { story_id: req.story_id }).await
}

pub(crate) async fn survey_start_survey(
    ctx: PostContext<'_>,
    req: request::StartSurveyRequest,
) -> PlayerResponse {
    if req.survey_id.trim().is_empty() {
        return bad_request();
    }
    if let Some(url) = ctx.state.survey_url(&req.survey_id) {
        let encoded = serde_json::Value::String(url.to_owned()).to_string();
        return json_ok(dtnext_contract::response::survey_start_survey_body(encoded.as_bytes()));
    }
    json_status(
        StatusCode::BAD_REQUEST,
        dtnext_contract::errors::body_with_msg(
            dtnext_contract::errors::RULE_BAD_REQUEST,
            "问卷服务暂不可用",
        ),
    )
}

pub(crate) async fn april_fool_act3_battle_start(
    ctx: PostContext<'_>,
    req: request::Act3FunBattleStartRequst,
) -> PlayerResponse {
    april_fool(ctx, "act3fun", "battleStart", serde_json::json!({"stageId": req.stage_id})).await
}

pub(crate) async fn april_fool_act3_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act3FunBattleFinishRequest,
) -> PlayerResponse {
    finish_april_fool_battle(ctx, "act3fun", req.data, req.battle_data).await
}

pub(crate) async fn april_fool_act4_battle_start(
    ctx: PostContext<'_>,
    req: request::Act4FunBattleStartRequst,
) -> PlayerResponse {
    april_fool(ctx, "act4fun", "battleStart", serde_json::json!({"stageId": req.stage_id})).await
}

pub(crate) async fn april_fool_act4_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act4FunBattleFinishRequest,
) -> PlayerResponse {
    finish_april_fool_battle(ctx, "act4fun", req.data, req.battle_data).await
}

pub(crate) async fn april_fool_act5_battle_start(
    ctx: PostContext<'_>,
    req: request::Act5FunBattleStartRequst,
) -> PlayerResponse {
    april_fool(ctx, "act5fun", "battleStart", serde_json::json!({"stageId": req.stage_id})).await
}

pub(crate) async fn april_fool_act5_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act5FunBattleFinishRequest,
) -> PlayerResponse {
    finish_april_fool_battle(ctx, "act5fun", req.data, req.battle_data).await
}

pub(crate) async fn april_fool_act6_battle_start(
    ctx: PostContext<'_>,
    req: request::Act6FunBattleStartRequest,
) -> PlayerResponse {
    april_fool(ctx, "act6fun", "battleStart", serde_json::json!({"stageId": req.stage_id})).await
}

pub(crate) async fn april_fool_act6_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act6FunBattleFinishRequest,
) -> PlayerResponse {
    finish_april_fool_battle(ctx, "act6fun", req.data, req.battle_data).await
}

pub(crate) async fn april_fool_act7_battle_start(
    ctx: PostContext<'_>,
    req: request::Act7FunBattleStartRequst,
) -> PlayerResponse {
    april_fool(ctx, "act7fun", "battleStart", serde_json::json!({"stageId": req.stage_id})).await
}

pub(crate) async fn april_fool_act7_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act7FunBattleFinishRequest,
) -> PlayerResponse {
    finish_april_fool_battle(ctx, "act7fun", req.data, req.battle_data).await
}

pub(crate) async fn april_fool_act6_recv_reward(
    ctx: PostContext<'_>,
    req: request::Act6FunReceiveRewardsRequest,
) -> PlayerResponse {
    april_fool(ctx, "act6fun", "recvReward", serde_json::json!({"rewardId": req.reward_id})).await
}

pub(crate) async fn april_fool_act4_live_settle(
    ctx: PostContext<'_>,
    req: request::Act4FunLiveSettleRequest,
) -> PlayerResponse {
    if !req.process.is_array() {
        return bad_request();
    }
    april_fool(
        ctx,
        "act4fun",
        "liveSettle",
        serde_json::json!({"liveId": req.live_id, "process": req.process}),
    )
    .await
}

pub(crate) async fn april_fool_act4_recv_mission(
    ctx: PostContext<'_>,
    _: request::Act4FunReceiveMissionRequest,
) -> PlayerResponse {
    april_fool(ctx, "act4fun", "recvMission", serde_json::json!({})).await
}

async fn finish_april_fool_battle(
    ctx: PostContext<'_>,
    family: &str,
    data: String,
    battle_data: serde_json::Value,
) -> PlayerResponse {
    if !battle_data.is_object() {
        return bad_request();
    }
    april_fool(ctx, family, "battleFinish", serde_json::json!({"data": data, "battleData": battle_data}))
        .await
}

async fn april_fool(
    ctx: PostContext<'_>,
    family: &str,
    action: &str,
    args: serde_json::Value,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::activity::AprilFoolCommand {
            family: family.to_owned(),
            action: action.to_owned(),
            args,
        })
        .await
}
