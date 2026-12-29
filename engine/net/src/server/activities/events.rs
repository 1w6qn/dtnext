use crate::server::*;
use crate::server::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::backflow::NativeRewardClaim;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::activity::{Act5D1, Act5D1Action, BackflowNativeReward};

crate::server::bindings::forward_commands! {
    event_routes => request;
    manual { survey_start_survey, }
    [BackflowNativeReward { action = NativeRewardClaim }] {
        backflow_v2_get_disposable_reward as Welcome,
        backflow_v2_auto_get_reward as AllMissions,
        backflow_v2_get_point_reward as Points,
    }
    [BackflowNativeReward { action: NativeRewardClaim() }] {
        backflow_v2_get_sign_in_reward as SignIn,
        backflow_v2_get_mission_reward as MissionGroup,
    }
    [Act5D1 { action: Act5D1Action }] {
        act5d1_get_info as GetInfo, act5d1_get_goods_list as GetGoodsList,
        act5d1_buy_rune as BuyRune, act5d1_buy_goods as BuyGoods,
    }
    [player_ops::activity] {
        user_check_in as CheckIn, backflow_claim, act3d0_get_gacha_info as Act3D0GachaInfo,
        default_activity_shop_info,
        template_trap_set_trap_squad as TemplateTrapSetSquad,
        backflow_v2_get_show_detail as BackflowV2ShopPreview,
    }
}

pub(crate) async fn survey_start_survey(
    ctx: PostContext<'_>,
    req: request::StartSurveyRequest,
) -> PlayerResponse {
    if let Some(url) = ctx.state.survey_url(&req.survey_id) {
        let encoded = serde_json::Value::String(url.to_owned()).to_string();
        return json_ok(dtnext_contract::response::event_routes_survey_start_survey_body(encoded.as_bytes()));
    }
    json_status(
        StatusCode::BAD_REQUEST,
        dtnext_contract::errors::body_with_msg(
            dtnext_contract::errors::RULE_BAD_REQUEST,
            "问卷服务暂不可用",
        ),
    )
}
