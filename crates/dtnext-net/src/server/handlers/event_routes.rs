use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::backflow::NativeRewardClaim;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::activity::Act5D1Action;

crate::bindings::forward_commands! {
    event_routes => request {
        act5d1_get_info(req) => player_ops::activity::Act5D1 {
            action: Act5D1Action::GetInfo {
                activity_id: req.activity_id,
                keys: req.keys.unwrap_or_default(),
            },
        };
        act5d1_get_goods_list(req) =>
            player_ops::activity::Act5D1 {
                action: Act5D1Action::GetGoodsList { activity_id: req.activity_id },
            };
        act5d1_buy_rune(req) => player_ops::activity::Act5D1 {
            action: Act5D1Action::BuyRune {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                rune_id: req.rune_id,
            },
        };
        act5d1_buy_goods(req) => player_ops::activity::Act5D1 {
            action: Act5D1Action::BuyGoods {
                activity_id: req.activity_id,
                good_id: req.good_id,
                count: req.count,
            },
        };
        backflow_v2_get_show_detail(req) =>
            player_ops::activity::BackflowV2ShopPreview { shop_ids: req.shop_id_list };
        backflow_v2_get_disposable_reward(_) =>
            player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Welcome };
        backflow_v2_get_sign_in_reward(req) =>
            player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::SignIn(req.index) };
        backflow_v2_get_mission_reward(req) =>
            player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::MissionGroup(req.group_id) };
        backflow_v2_auto_get_reward(_) =>
            player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::AllMissions };
        backflow_v2_get_point_reward(_) =>
            player_ops::activity::BackflowNativeReward { action: NativeRewardClaim::Points };
    };
    manual { survey_start_survey, }
    [player_ops::activity] {
        user_check_in as CheckIn, backflow_claim,
        default_activity_shop_info,
        template_trap_set_trap_squad as TemplateTrapSetSquad,
    }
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
