use std::collections::BTreeMap;

use dtnext_rules::{multiplay_v3::Action as V3, multiplay_verify2::Action as Verify2};
use dtnext_shard::player_ops::multiplay::{MultiplayV3, MultiplayVerify2};
use serde_json::{Map, Value, json};

use crate::bindings::PlayerResponse;
use crate::multiplay_v3::{BattleStart, MatchOptions};
use crate::server::{PostContext, json_value, send_to_shard, service_unavailable};

macro_rules! lobby_commands {
    ($domain:ident => $version:ident($op:ident); $($specific:tt)*) => {
        $crate::bindings::json_commands! {
            $domain => operation $op(Action);
            $($specific)*
            handle create_team(ctx, req) => $version.handle(&ctx, &req.activity_id, Request::Create).await;
            handle join_team(ctx, req) => $version.handle(&ctx, &req.activity_id, Request::Join(req.team_id)).await;
            handle start_match(ctx, req) => $version.handle(&ctx, &req.activity_id, Request::Match(req.option)).await;
            handle query_match(ctx, req) =>
                $version.handle(&ctx, &req.activity_id, Request::Query(req.need_leave == Some(1))).await;
            handle guide_battle_finish(ctx, req) => {
                let mut req = req;
                req.give_up.get_or_insert(false);
                ctx.player().execute($op { action: Action::GuideBattleFinish, args: req.into_args() }).await
            };
            handle battle_start(ctx, req) => {
                let player = ctx.player();
                let args = $version.start_args(&ctx, &req.activity_id, &req.scene_id);
                player.execute($op { action: Action::BattleStart, args }).await
            };
        }
    };
}
pub(super) use lobby_commands;

pub(super) enum Lobby {
    V3,
    Verify2,
}

pub(super) enum Request {
    Create,
    Join(String),
    Match(Value),
    Query(bool),
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LobbyReply {
    result: i64,
    profile: Option<Value>,
    stages: Option<BTreeMap<String, Vec<String>>>,
    match_options: Option<MatchOptions>,
    player_data_delta: Option<Value>,
    push_message: Option<Value>,
}

enum Destination {
    Create(String),
    Join(String),
    Match(String),
    Query(bool),
}

impl Lobby {
    pub(super) fn start_args(self, ctx: &PostContext<'_>, activity: &str, scene: &str) -> Value {
        match ctx.state.multiplay_v3.start_battle(&ctx.uid, activity, scene) {
            Some(battle) => self.battle_args(ctx, activity, battle, None),
            None => json!({"activityId": activity, "sceneId": scene}),
        }
    }

    pub(super) fn finish_args(self, ctx: &PostContext<'_>, activity: &str) -> Value {
        match ctx.state.multiplay_v3.finish_battle(&ctx.uid, activity) {
            Some(finish) => self.battle_args(ctx, activity, finish.battle, Some(finish.outcome)),
            None => json!({"activityId": activity}),
        }
    }

    fn battle_args(
        self,
        ctx: &PostContext<'_>,
        activity: &str,
        battle: BattleStart,
        outcome: Option<Value>,
    ) -> Value {
        let mut args = json!({
            "activityId": activity,
            "sceneId": battle.scene_id,
            "stageId": battle.stage_id,
            "modeId": battle.mode_id,
            "partnerUid": battle.partner_uid,
            "mentor": battle.mentor,
        });
        match self {
            Self::V3 => {
                args["photoPlayers"] = battle.photo_players;
                args["reverse"] = json!(battle.reverse);
            }
            Self::Verify2 => args["randomStage"] = json!(battle.random_stage),
        }
        if matches!(self, Self::V3) || outcome.is_some() {
            let friend = ctx.state.social.read(|social| social.has_friend(&ctx.uid, &battle.partner_uid));
            args["isFriend"] = json!(friend);
        }
        if let Some(outcome) = outcome {
            args["outcome"] = outcome;
        }
        args
    }

    pub(super) async fn handle(
        self, ctx: &PostContext<'_>, activity: &str, request: Request,
    ) -> PlayerResponse {
        let state = ctx.state.as_ref();
        let uid = ctx.uid.as_str();
        let now = ctx.clock.server_time_seconds();
        let gateway = &state.multiplay_v3;
        let mut args = json!({"activityId": activity});
        let (v3, verify2, destination) = match request {
            Request::Create => {
                let Some(host) = gateway.address(ctx.host) else { return service_unavailable() };
                (V3::CreateTeam, Verify2::CreateTeam, Destination::Create(host))
            }
            Request::Join(team) => (V3::JoinTeam, Verify2::JoinTeam, Destination::Join(team)),
            Request::Match(option) => {
                let Some(host) = gateway.address(ctx.host) else { return service_unavailable() };
                args["option"] = option;
                (V3::StartMatch, Verify2::StartMatch, Destination::Match(host))
            }
            Request::Query(leave) => (V3::QueryMatch, Verify2::QueryMatch, Destination::Query(leave)),
        };
        let out = match self {
            Self::V3 => send_to_shard(state, uid, now, MultiplayV3 { action: v3, args }).await,
            Self::Verify2 => send_to_shard(state, uid, now, MultiplayVerify2 { action: verify2, args }).await,
        };
        let reply: LobbyReply = match super::decode_reply(out, Some("invalid lobby reply")) {
            Ok(reply) => reply,
            Err(response) => return response,
        };
        let mut response = Map::new();
        if !matches!((&self, &destination), (Self::Verify2, Destination::Query(_))) {
            let Some(delta) = reply.player_data_delta else { return service_unavailable() };
            response.insert("playerDataDelta".into(), delta);
        }
        if let Some(messages) = reply.push_message {
            response.insert("pushMessage".into(), messages);
        }
        let mut packet = if reply.result != 0 {
            json!({"result": reply.result, "team": null})
        } else {
            match (destination, reply.profile, reply.stages, reply.match_options) {
                (Destination::Query(leave), ..) => gateway.query(uid, activity, leave),
                (Destination::Join(team), Some(profile), Some(stages), _) => {
                    gateway.join(uid, activity, &team, profile, stages)
                }
                (Destination::Create(host), Some(profile), Some(stages), _) => {
                    gateway.create(uid, activity, host, profile, stages)
                }
                (Destination::Match(host), Some(profile), Some(stages), Some(options)) => {
                    gateway.queue(uid, activity, host, profile, stages, options)
                }
                _ => return service_unavailable(),
            }
        };
        response.insert("result".into(), packet["result"].take());
        if !matches!(v3, V3::StartMatch) {
            response.insert("team".into(), packet["team"].take());
        }
        json_value(Value::Object(response))
    }
}
