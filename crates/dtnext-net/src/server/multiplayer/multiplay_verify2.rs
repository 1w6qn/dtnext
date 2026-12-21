use super::lobby::{Lobby::Verify2, Request};
use dtnext_contract::request;
use dtnext_rules::multiplay_verify2::Action;
use dtnext_shard::player_ops::multiplay::MultiplayVerify2;
use serde_json::json;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

crate::bindings::json_commands! {
    operation MultiplayVerify2;
    get_info(Act2VMultiQueryGetInfoRequest) => Action::GetInfo, { "activityId": activity_id };
    report(Act2VMultiReportRequest) => Action::Report, { "activityId": activity_id, "reasons": reasons };
    guide_battle_start(Act2VMultiGuideBattleStartRequest) => Action::GuideBattleStart,
        { "activityId": activity_id, "stageId": stage_id };
    set_squads(Act2VMultiSetSquadsRequest) => Action::SetSquads,
        { "activityId": activity_id, "preferSlots": prefer_slots, "backupSlots": backup_slots };
}

super::lobby::lobby_commands! {
    Verify2(req) {
        create_team(Act2VMultiCreateTeamRequest) => Request::Create;
        join_team(Act2VMultiJoinTeamRequest) => Request::Join(req.team_id);
        start_match(Act2VMultiStartMatchRequest) => Request::Match(req.option);
        query_match(Act2VMultiQueryMatchRequest) => Request::Query(req.need_leave == Some(1));
    }
}

crate::bindings::player_commands! {
    guide_battle_finish(request: request::Act2VMultiGuideBattleFinishRequest) => MultiplayVerify2 {
        action: Action::GuideBattleFinish,
        args: json!({
            "activityId": request.activity_id,
            "data": request.data,
            "battleData": request.battle_data,
            "giveUp": request.give_up.unwrap_or(false),
            "normal": request.normal,
            "football": request.football,
            "defence": request.defence,
        }),
    };
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::Act2VMultiBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = Verify2.start_args(&ctx, &request.activity_id, &request.scene_id);
    player.execute(MultiplayVerify2 { action: Action::BattleStart, args }).await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    request: request::Act2VMultiBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = Verify2.finish_args(&ctx, &request.activity_id);
    player.execute(MultiplayVerify2 { action: Action::BattleFinish, args }).await
}
