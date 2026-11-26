use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::json;

use super::{bad_request, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    host: &str,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! parse {
        ($request:ty) => {
            match <$request>::parse(body) {
                Ok(request) => request,
                Err(_) => return Ok(bad_request()),
            }
        };
    }
    let (action, args) = match handler {
        Handler::AutoChessSyncInfo => {
            let request = parse!(request::ActAutoChessSyncInfoRequest);
            ("syncInfo", json!({"actId": request.act_id}))
        }
        Handler::AutoChessCreateTeam => {
            let request = parse!(request::AutoChessCreateTeamRequest);
            let Some(server_address) = state.autochess_address(host) else {
                return Ok(service_unavailable());
            };
            (
                "createTeam",
                json!({
                    "activityId": request.activity_id,
                    "modeId": request.mode_id,
                    "matchOpt": request.match_opt,
                    "matchFlag": request.match_flag,
                    "serverAddress": server_address,
                }),
            )
        }
        Handler::AutoChessGetSceneInfo => {
            let request = parse!(request::ActAutoChessGetSceneInfoRequest);
            (
                "getSceneInfo",
                json!({
                    "actId": request.act_id,
                    "gameId": request.game_id,
                    "serverAddress": state.autochess_address(host),
                }),
            )
        }
        Handler::AutoChessQuitGame => {
            let request = parse!(request::AutoChessQuitGameRequest);
            (
                "quitGame",
                json!({"activityId": request.activity_id, "gameId": request.game_id}),
            )
        }
        Handler::AutoChessSetChessPoolDeploy => {
            let request = parse!(request::AutoChessSetChessPoolDeployRequest);
            (
                "setChessPoolDeploy",
                json!({"actId": request.act_id, "chessPool": request.chess_pool}),
            )
        }
        Handler::AutoChessSetChessPoolDiyChar => {
            let request = parse!(request::AutoChessSetChessPoolDiyCharRequest);
            (
                "setChessPoolDiyChar",
                json!({"actId": request.act_id, "diyChessPool": request.diy_chess_pool}),
            )
        }
        Handler::AutoChessRemoveChessPoolChar => {
            let request = parse!(request::AutoChessRemoveChessPoolCharRequest);
            (
                "removeChessPoolChar",
                json!({"actId": request.act_id, "chessId": request.chess_id}),
            )
        }
        Handler::AutoChessStartGuideBattle => {
            let request = parse!(request::AutoChessTrainingBattleStartRequest);
            (
                "startGuideBattle",
                json!({"activityId": request.activity_id, "stageId": request.stage_id}),
            )
        }
        Handler::AutoChessFinishGuideBattle => {
            let request = parse!(request::AutoChessTrainingBattleFinishRequest);
            (
                "finishGuideBattle",
                json!({
                    "activityId": request.activity_id, "data": request.data, "battleData": request.battle_data,
                }),
            )
        }
        Handler::AutoChessMultiBattleStart => {
            let request = parse!(request::AutoChessMultiBattleStartRequest);
            (
                "multiBattleStart",
                json!({"activityId": request.activity_id, "sceneId": request.scene_id}),
            )
        }
        Handler::AutoChessMultiBattleFinish => {
            let request = parse!(request::AutoChessMultiBattleFinishRequest);
            (
                "multiBattleFinish",
                json!({
                    "activityId": request.activity_id,
                    "sceneId": request.scene_id,
                    "data": request.data,
                    "battleData": request.battle_data,
                }),
            )
        }
        Handler::AutoChessSettleGame => {
            let request = parse!(request::AutoChessSettleGameRequest);
            (
                "settleGame",
                json!({"activityId": request.activity_id, "quitBattle": request.quit_battle}),
            )
        }
        Handler::AutoChessGetGoodList => {
            let request = parse!(request::TemplateGetGoodListRequest);
            ("getGoodList", json!({"shopId": request.shop_id}))
        }
        Handler::AutoChessBuyGood => {
            let request = parse!(request::TemplateBuyGoodRequest);
            (
                "buyGood",
                json!({"shopId": request.shop_id, "goodId": request.good_id, "count": request.count}),
            )
        }
        Handler::AutoChessRecvAccumulativePrize => {
            let request = parse!(request::TemplateRecvAccumulativePrizeRequest);
            ("recvAccumulativePrize", json!({"shopId": request.shop_id}))
        }
        Handler::AutoChessChooseSkin => {
            let request = parse!(request::AutoChessChooseSkinRequest);
            ("chooseSkin", json!({"skinId": request.skin_id}))
        }
        Handler::AutoChessChooseSkinVoice => {
            let request = parse!(request::AutoChessChooseSkinVoiceRequest);
            (
                "chooseSkinVoice",
                json!({"skinId": request.skin_id, "voiceLan": request.voice_lan}),
            )
        }
        _ => return Ok(bad_request()),
    };
    let now = clock.server_time_seconds();
    let uid_for_shard = uid.to_string();
    let result = send_to_shard(state, uid, |reply| ShardRequest::AutoChess {
        uid: uid_for_shard,
        now,
        action,
        args,
        reply,
    })
    .await;
    Ok(shard_reply(result, 200))
}
