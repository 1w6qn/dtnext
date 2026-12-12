use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::backflow::NativeRewardClaim;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::activity::Act5D1Action;

crate::bindings::player_commands! {
    default_activity_shop_info(req: request::ActivityGetShopListRequest) =>
        player_ops::activity::DefaultActivityShopInfo { activity_id: req.activity_id };
    default_activity_exchange_shop(req: request::ActivityFirstExchangeShopRequest) =>
        player_ops::activity::DefaultActivityExchangeShop {
            activity_id: req.activity_id,
            good_id: req.good_id,
            count: req.count,
        };
    type_act9d0_read_news(req: request::Act9D0ReadNewsRequest) =>
        player_ops::activity::Act9D0ReadNews {
            activity_id: req.activity_id,
            news_ids: req.news_ids,
        };
    act5d0_get_reward(req: request::Act5D0MileStoneRequest) =>
        player_ops::activity::Act5D0ClaimReward {
            activity_id: req.activity_id,
            reward_id: req.reward_id,
        };
    act5d1_get_info(req: request::Act5D1GetDetailRequest) => player_ops::activity::Act5D1 {
        action: Act5D1Action::GetInfo {
            activity_id: req.activity_id,
            keys: req.keys.unwrap_or_default(),
        },
    };
    act5d1_get_goods_list(req: request::Act5D1GetGoodsListRequest) =>
        player_ops::activity::Act5D1 {
            action: Act5D1Action::GetGoodsList { activity_id: req.activity_id },
        };
    act5d1_buy_rune(req: request::Act5D1BuyRuneRequest) => player_ops::activity::Act5D1 {
        action: Act5D1Action::BuyRune {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            rune_id: req.rune_id,
        },
    };
    act5d1_buy_goods(req: request::Act5D1BuyGoodsRequest) => player_ops::activity::Act5D1 {
        action: Act5D1Action::BuyGoods {
            activity_id: req.activity_id,
            good_id: req.good_id,
            count: req.count,
        },
    };
    act36side_confirm_dex_nav_reward(req: request::FoodHandbookClaimCollectRewardRequest) =>
        player_ops::side_story::Act36SideClaim { activity_id: req.activity_id };
    act55side_settle_game(req: request::Act55SideSettleGameRequest) =>
        player_ops::side_story::Act55SideSettleGame {
            activity_id: req.activity_id,
            newspaper_id: req.newspaper_id,
            cards: req.card_list,
        };
    user_check_in(_: request::CheckInRequest) => player_ops::activity::CheckIn {};
    user_recv_long_term_check_in_reward(req: request::ReceiveLongTermCheckInRewardRequest) =>
        player_ops::activity::UserRecvLongTermCheckInReward { group_id: req.group_id };
    activity_get_chain_log_in_reward(req: request::GetChainLogInRewardRequest) =>
        player_ops::activity::ActivityChainLogInReward { index: req.index };
    activity_get_chain_log_in_final_rewards(_: request::GetChainLogInFinalRewardsRequest) =>
        player_ops::activity::ActivityChainLogInFinalRewards {};
    backflow_v2_get_show_detail(req: request::BackflowV2GetShowDetailRequest) =>
        player_ops::activity::BackflowV2ShopPreview { shop_ids: req.shop_id_list };
    backflow_v2_get_disposable_reward(_: request::BackflowV2GetDisposableRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Welcome };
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

crate::bindings::player_commands! {
    backflow_v2_auto_get_reward(_: request::BackflowV2AutoGetRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::AllMissions };
    backflow_v2_get_point_reward(_: request::BackflowV2GetPointRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Points };
    backflow_claim(req: request::BackflowClaimRequest) => player_ops::activity::BackflowClaim {
        kind: req.kind.to_owned(),
        id: req.id,
        index: req.index,
    };
    activity_get_open_server_check_in_reward(req: request::GetOpenServerCheckInRewardRequest) =>
        player_ops::activity::ActivityOpenServerCheckInReward { index: req.index };
    template_trap_set_trap_squad(req: request::SetTemplateTrapRequest) =>
        player_ops::activity::TemplateTrapSetSquad {
            trap_domain_id: req.trap_domain_id,
            trap_squad: req.trap_squad,
        };
    performance_story_start_story(req: request::PerformanceStoryRequest) =>
        player_ops::activity::PerformanceStoryStart { story_id: req.story_id };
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
