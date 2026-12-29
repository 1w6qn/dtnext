use dtnext_contract::{request, BodyError};
use dtnext_rules::sandbox_v3::Action;
use dtnext_shard::player_ops::sandbox::SandboxV3;
use serde_json::json;

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::json_commands! {
    sandbox_v3 => operation SandboxV3(Action);
    manual [battle_finish, init_recruit];
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: Result<request::SandboxV3BattleFinishRequest, BodyError>,
) -> PlayerResponse {
    let req = match req {
        Ok(req) => req,
        Err(error) => {
            // BodyError contains only a schema field name or a fixed error class.
            tracing::warn!(route = "/sandboxPerm/sandboxV3/battleFinish", stage = "request", %error, "sandbox finish rejected");
            return crate::server::bad_request();
        }
    };
    let response = ctx
        .player()
        .execute(SandboxV3 {
            action: Action::BattleFinish,
            args: req.into_args(),
        })
        .await;
    if !response.status().is_success() {
        tracing::warn!(
            route = "/sandboxPerm/sandboxV3/battleFinish",
            status = response.status().as_u16(),
            "sandbox finish response"
        );
    }
    response
}

pub(crate) async fn init_recruit(
    ctx: PostContext<'_>,
    req: request::SandboxV3InitRecruitRequest,
) -> PlayerResponse {
    let friend = &req.assist_friend;
    ctx.execute_with_assist(friend, |snapshot| {
        let mut args = json!({
            "topicId": req.topic_id,
            "ownChars": req.own_chars,
            "assistFriend": null,
        });
        if !snapshot.is_null() {
            args["assistFriend"] = json!({
                "uid": friend["uid"],
                "assistSlotIndex": friend["assistSlotIndex"],
                "charId": snapshot["charId"],
            });
            args["assistSnapshot"] = snapshot;
        }
        SandboxV3 {
            action: Action::InitRecruit,
            args,
        }
    })
    .await
}
