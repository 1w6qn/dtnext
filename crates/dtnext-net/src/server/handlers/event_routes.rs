use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::backflow::NativeRewardClaim;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::activity::Act5D1Action;

crate::bindings::forward_commands! {
    event_routes;
    [player_ops::activity] {
        default_activity_shop_info, default_activity_exchange_shop,
        type_act9d0_read_news as Act9D0ReadNews, act5d0_get_reward as Act5D0ClaimReward,
        user_recv_long_term_check_in_reward,
        activity_get_chain_log_in_reward as ActivityChainLogInReward,
        activity_get_open_server_check_in_reward as ActivityOpenServerCheckInReward,
        template_trap_set_trap_squad as TemplateTrapSetSquad,
        performance_story_start_story as PerformanceStoryStart,
    }
    [player_ops::side_story] {
        act36side_confirm_dex_nav_reward as Act36SideClaim,
    }
}

crate::bindings::player_commands! {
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
    act55side_settle_game(req: request::Act55SideSettleGameRequest) =>
        player_ops::side_story::Act55SideSettleGame {
            activity_id: req.activity_id,
            newspaper_id: req.newspaper_id,
            cards: req.card_list,
        };
    user_check_in(_: request::CheckInRequest) => player_ops::activity::CheckIn {};
    activity_get_chain_log_in_final_rewards(_: request::GetChainLogInFinalRewardsRequest) =>
        player_ops::activity::ActivityChainLogInFinalRewards {};
    backflow_v2_get_show_detail(req: request::BackflowV2GetShowDetailRequest) =>
        player_ops::activity::BackflowV2ShopPreview { shop_ids: req.shop_id_list };
    backflow_v2_get_disposable_reward(_: request::BackflowV2GetDisposableRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Welcome };
    backflow_v2_get_sign_in_reward(req: request::BackflowV2GetSignInRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::SignIn(req.index) };
    backflow_v2_get_mission_reward(req: request::BackflowV2GetMissionRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::MissionGroup(req.group_id) };
    backflow_v2_auto_get_reward(_: request::BackflowV2AutoGetRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::AllMissions };
    backflow_v2_get_point_reward(_: request::BackflowV2GetPointRewardRequest) =>
        player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Points };
    backflow_claim(req: request::BackflowClaimRequest) => player_ops::activity::BackflowClaim {
        kind: req.kind.to_owned(),
        id: req.id,
        index: req.index,
    };
}

pub(crate) async fn survey_start_survey(
    ctx: PostContext<'_>,
    req: request::StartSurveyRequest,
) -> PlayerResponse {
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

macro_rules! april_fool_battles {
    ($($family:literal => $start:ident($begin:ident), $finish:ident($end:ident);)+) => {
        crate::bindings::player_commands! {
            $(
                $start(req: request::$begin) => april_fool(
                    $family, "battleStart", serde_json::json!({"stageId": req.stage_id}),
                );
                $finish(req: request::$end) => april_fool(
                    $family, "battleFinish",
                    serde_json::json!({"data": req.data, "battleData": req.battle_data}),
                );
            )+
        }
    };
}

april_fool_battles! {
    "act3fun" => april_fool_act3_battle_start(Act3FunBattleStartRequst),
        april_fool_act3_battle_finish(Act3FunBattleFinishRequest);
    "act4fun" => april_fool_act4_battle_start(Act4FunBattleStartRequst),
        april_fool_act4_battle_finish(Act4FunBattleFinishRequest);
    "act5fun" => april_fool_act5_battle_start(Act5FunBattleStartRequst),
        april_fool_act5_battle_finish(Act5FunBattleFinishRequest);
    "act6fun" => april_fool_act6_battle_start(Act6FunBattleStartRequest),
        april_fool_act6_battle_finish(Act6FunBattleFinishRequest);
    "act7fun" => april_fool_act7_battle_start(Act7FunBattleStartRequst),
        april_fool_act7_battle_finish(Act7FunBattleFinishRequest);
}

crate::bindings::player_commands! {
    april_fool_act6_recv_reward(req: request::Act6FunReceiveRewardsRequest) =>
        april_fool("act6fun", "recvReward", serde_json::json!({"rewardId": req.reward_id}));
    april_fool_act4_live_settle(req: request::Act4FunLiveSettleRequest) =>
        april_fool("act4fun", "liveSettle", serde_json::json!({"liveId": req.live_id, "process": req.process}));
    april_fool_act4_recv_mission(_: request::Act4FunReceiveMissionRequest) =>
        april_fool("act4fun", "recvMission", serde_json::json!({}));
}

fn april_fool(
    family: &str,
    action: &str,
    args: serde_json::Value,
) -> player_ops::activity::AprilFoolCommand {
    player_ops::activity::AprilFoolCommand {
        family: family.to_owned(),
        action: action.to_owned(),
        args,
    }
}
