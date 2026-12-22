pub(super) mod boss_rush {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::boss_rush::{BossRush, BossRushCommand};

    crate::bindings::player_commands! {
        battle_start(req: request::BossRushStartBattleRequest, execute_with_assist(assist_friend)) => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Start {
                stage_id: req.stage_id,
                team_id: req.team_id.unwrap_or_default(),
                own_slots: req.own_slots,
                assist_friend,
            },
        };
        battle_finish(req: request::BossRushFinishBattleRequest) prepare {
            if !req.battle_data.is_object() {
                return bad_request();
            }
        } => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Finish { data: req.data, battle_data: req.battle_data },
        };
        relic_select(req: request::BossRushRelicSelectRequest) => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::SelectRelic { relic_id: req.relic_id },
        };
        relic_upgrade(req: request::BossRushRelicUpgradeRequest) => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::UpgradeRelic { relic_id: req.relic_id },
        };
    }
}

pub(super) mod sandbox_v2 {
    use dtnext_rules::sandbox_v2::Action;
    use dtnext_shard::player_ops::sandbox::SandboxV2 as SandboxCommand;

    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;

    crate::bindings::json_commands! {
        sandbox_v2 => operation SandboxCommand(Action);
    }
}

pub(super) mod sandbox_v3 {
    use dtnext_contract::{request, BodyError};
    use dtnext_rules::sandbox_v3::Action;
    use dtnext_shard::player_ops::sandbox::SandboxV3 as SandboxCommand;
    use serde_json::json;

    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;

    crate::bindings::json_commands! {
        sandbox_v3 => operation SandboxCommand(Action);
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
            .execute(SandboxCommand {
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
            SandboxCommand {
                action: Action::InitRecruit,
                args,
            }
        })
        .await
    }
}
