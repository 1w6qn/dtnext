pub(super) mod multiplay {
    use dtnext_contract::request;
    use dtnext_rules::multiplay::Action;
    use dtnext_shard::player_ops::multiplay::Multiplay;
    use serde_json::{json, Map, Value};

    use crate::bindings::PlayerResponse;
    use crate::server::{
        bad_request, json_ok, json_value, send_to_shard, service_unavailable, PostContext,
    };
    use crate::state::ServerState;

    use crate::multiplay::RoomCommand;

    async fn room_command(
        gateway: &crate::multiplay::Gateway,
        request: RoomCommand,
    ) -> Result<Value, PlayerResponse> {
        gateway
            .dispatch(request)
            .await
            .map_err(|_| service_unavailable())
    }

    pub(in crate::server) const UPLOAD_BODY_LIMIT: usize = 1024 * 1024;

    crate::bindings::json_commands! {
        multiplay => operation Multiplay(Action);
        manual [
            battle_start, create_team, get_friend_team_list, join_team,
            upload_client_log, query_match, start_match,
        ];
        via status [battle_finish, get_forbidden_status];
    }

    pub(crate) async fn create_team(
        ctx: PostContext<'_>,
        request: request::Act17D1CreateTeamRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        if !matches!(request.pos, 1 | 2) || !matches!(request.is_public, 0 | 1) {
            return bad_request();
        }
        admission(
            &ctx,
            now,
            request.activity_id,
            Admission::Create {
                stage: request.stage_id,
                position: request.pos as i32,
                public: request.is_public == 1,
            },
        )
        .await
    }

    pub(crate) async fn join_team(
        ctx: PostContext<'_>,
        request: request::Act17D1JoinTeamRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        admission(
            &ctx,
            now,
            request.activity_id,
            Admission::Join(request.team_id),
        )
        .await
    }

    pub(crate) async fn get_friend_team_list(
        ctx: PostContext<'_>,
        request: request::Act17D1GetFriendTeamListRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        lobby_status(
            &ctx,
            now,
            request.activity_id,
            Action::GetFriendTeamList,
            false,
        )
        .await
    }

    pub(crate) async fn start_match(
        ctx: PostContext<'_>,
        request: request::StartMatchRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        let Value::Array(pairs) = request.match_pair_list else {
            return bad_request();
        };
        let choices = pairs
            .into_iter()
            .filter_map(|mut pair| {
                let position @ (1 | 2) = pair["position"].as_i64()? else {
                    return None;
                };
                let Value::String(stage) = pair.get_mut("stage")?.take() else {
                    return None;
                };
                Some((stage, position as i32))
            })
            .collect();
        admission(&ctx, now, request.activity_id, Admission::Match(choices)).await
    }

    pub(crate) async fn query_match(
        ctx: PostContext<'_>,
        request: request::QueryMatchRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        lobby_status(
            &ctx,
            now,
            request.activity_id,
            Action::QueryMatch,
            request.need_leave == Some(1),
        )
        .await
    }

    pub(crate) async fn battle_start(
        ctx: PostContext<'_>,
        request: request::Act17D1BattleStartRequest,
    ) -> PlayerResponse {
        let player = ctx.player();
        let mut args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
        let Ok(battle) = ctx
            .state
            .multiplay
            .battle_start(ctx.uid.clone(), request.activity_id, request.scene_id)
            .await
        else {
            return service_unavailable();
        };
        if let Some(battle) = battle {
            args["sceneId"] = json!(battle.scene_id);
            args["stageId"] = json!(battle.stage_id);
            args["partnerUid"] = json!(battle.partner_uid);
            args["startedAt"] = json!(battle.started_at);
        }
        player
            .execute(Multiplay {
                action: Action::BattleStart,
                args,
            })
            .await
    }

    pub(crate) async fn upload_client_log(
        ctx: PostContext<'_>,
        request: request::UploadLogRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        let uid = ctx.uid.as_str();
        let state = ctx.state.as_ref();
        if request.data.trim().is_empty() {
            return bad_request();
        }
        let Some(sink) = &state.multiplay_client_logs else {
            return service_unavailable();
        };
        let args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
        if let Err(response) = command_fields(state, uid, now, Action::UploadClientLog, args).await
        {
            return response;
        }
        if !sink
            .save(uid, request.activity_id, request.scene_id, request.data)
            .await
        {
            return service_unavailable();
        }
        json_ok(dtnext_contract::response::multiplay_upload_client_log_body(
            b"\"modified\":{},\"deleted\":{}",
            None,
        ))
    }

    async fn command_fields(
        state: &ServerState,
        uid: &str,
        now: i64,
        action: Action,
        args: Value,
    ) -> Result<Map<String, Value>, PlayerResponse> {
        let result = send_to_shard(state, uid, now, Multiplay { action, args }).await;
        super::decode_reply(result, Some("无效的罗德岛防御协议分片响应"))
    }

    enum Admission {
        Create {
            stage: String,
            position: i32,
            public: bool,
        },
        Join(String),
        Match(Vec<(String, i32)>),
    }

    async fn admission(
        ctx: &PostContext<'_>,
        now: i64,
        activity: String,
        request: Admission,
    ) -> PlayerResponse {
        let state = ctx.state.as_ref();
        let uid = ctx.uid.as_str();
        let action = match request {
            Admission::Create { .. } => Action::CreateTeam,
            Admission::Join(_) => Action::JoinTeam,
            Admission::Match(_) => Action::StartMatch,
        };
        let gateway = &state.multiplay;
        let policy = &state.multiplay_policy;
        if activity == dtnext_rules::multiplay::ID
            && (policy.close
                || policy.forbidden_for(uid, now) != 0
                || (policy.match_close && action == Action::StartMatch))
        {
            let mut fields = json!({"result":1,"playerDataDelta":{"modified":{},"deleted":{}}});
            if action != Action::StartMatch {
                fields["team"] = Value::Null;
            }
            return json_value(fields);
        }
        let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
            let Some(address) = gateway.address(ctx.host) else {
                return service_unavailable();
            };
            address
        } else {
            String::new()
        };
        let args = json!({"activityId": activity});
        let mut fields = match command_fields(state, uid, now, action, args).await {
            Ok(fields) => fields,
            Err(response) => return response,
        };
        let mut packet = match fields.get("result").and_then(Value::as_i64) {
            Some(result) if result != 0 => json!({"result": result, "team": null}),
            Some(_) => {
                let Some(profile) = fields.remove("profile") else {
                    return service_unavailable();
                };
                let Some(eligible) = fields.remove("eligible") else {
                    return service_unavailable();
                };
                let command = match request {
                    Admission::Create {
                        stage,
                        position,
                        public,
                    } => stage_eligible(&eligible[&stage]).then(|| RoomCommand::Create {
                        uid: uid.to_owned(),
                        activity,
                        address,
                        profile,
                        stage,
                        position,
                        public,
                    }),
                    Admission::Join(team) => Some(RoomCommand::Join {
                        uid: uid.to_owned(),
                        activity,
                        team,
                        profile,
                        eligible,
                    }),
                    Admission::Match(mut choices) => {
                        choices.retain(|(stage, _)| stage_eligible(&eligible[stage]));
                        (!choices.is_empty()).then(|| RoomCommand::Queue {
                            uid: uid.to_owned(),
                            activity,
                            address,
                            profile,
                            choices,
                        })
                    }
                };
                match command {
                    Some(command) => match room_command(gateway, command).await {
                        Ok(packet) => packet,
                        Err(response) => return response,
                    },
                    None => json!({"result": 3, "team": null}),
                }
            }
            None => return service_unavailable(),
        };
        fields.retain(|key, _| matches!(key.as_str(), "playerDataDelta" | "pushMessage"));
        fields.insert("result".into(), packet["result"].take());
        if matches!(action, Action::StartMatch) {
            if let Some(debug) = packet.get_mut("debug") {
                fields.insert("debug".into(), debug.take());
            }
        } else {
            fields.insert("team".into(), packet["team"].take());
        }
        json_value(Value::Object(fields))
    }

    fn stage_eligible(stage: &Value) -> bool {
        stage["unlocked"] == true && stage["hasSquad"] == true
    }

    async fn lobby_status(
        ctx: &PostContext<'_>,
        now: i64,
        activity: String,
        action: Action,
        leave: bool,
    ) -> PlayerResponse {
        let state = ctx.state.as_ref();
        let uid = ctx.uid.as_str();
        let args = json!({"activityId": activity});
        let fields = match command_fields(state, uid, now, action, args).await {
            Ok(fields) => fields,
            Err(response) => return response,
        };
        let gateway = &state.multiplay;
        if matches!(action, Action::GetFriendTeamList) {
            let friend_ids = state.social.read(|social| social.friend_ids(uid));
            return match room_command(
                gateway,
                RoomCommand::Friends {
                    activity,
                    friends: friend_ids,
                },
            )
            .await
            {
                Ok(list) => json_value(json!({"list": list})),
                Err(response) => response,
            };
        }
        if let Some(result) = fields
            .get("result")
            .and_then(Value::as_i64)
            .filter(|&code| code != 0)
        {
            return json_value(json!({"result": result, "team": null}));
        }
        match room_command(
            gateway,
            RoomCommand::Query {
                uid: uid.to_owned(),
                activity,
                leave,
            },
        )
        .await
        {
            Ok(packet) => json_value(packet),
            Err(response) => response,
        }
    }

    async fn status(
        ctx: &PostContext<'_>,
        now: i64,
        action: Action,
        args: Value,
    ) -> PlayerResponse {
        let state = ctx.state.as_ref();
        let uid = ctx.uid.as_str();
        let mut fields = match command_fields(state, uid, now, action, args).await {
            Ok(fields) => fields,
            Err(response) => return response,
        };
        if matches!(action, Action::BattleFinish) {
            let partner_uid = fields.remove("partnerUid");
            let is_friend = partner_uid
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|partner| state.social.read(|social| social.has_friend(uid, partner)));
            fields.insert("isFriend".into(), json!(is_friend));
        } else {
            let policy = &state.multiplay_policy;
            let closed = fields
                .get("multiplayerClose")
                .and_then(Value::as_bool)
                .unwrap_or(true)
                || policy.close
                || state.multiplay.address(ctx.host).is_none();
            return json_ok(
                dtnext_contract::response::multiplay_get_forbidden_status_body(
                    fields.get("frozen").and_then(Value::as_i64).unwrap_or(0),
                    policy.forbidden_for(uid, now),
                    closed,
                    closed || policy.match_close,
                    state.multiplay_client_logs.is_none(),
                ),
            );
        }
        json_value(Value::Object(fields))
    }
}

pub(super) mod multiplay_v3 {
    use super::lobby::{Lobby::V3, Request};
    use dtnext_contract::request;
    use dtnext_rules::multiplay_v3::Action;
    use dtnext_shard::player_ops::multiplay::MultiplayV3;
    use dtnext_shard::ShardResult;
    use serde_json::{json, Value};

    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use crate::server::{bad_request, json_ok, send_to_shard, shard_reply, social};
    use crate::state::ServerState;

    super::lobby::lobby_commands! {
        multiplay_v3 => V3(MultiplayV3);
        via update_and_deliver [get_info];
        handle battle_finish(ctx, req) => {
            let now = ctx.clock.server_time_seconds();
            let args = V3.finish_args(&ctx, &req.activity_id);
            update_and_deliver(&ctx, now, Action::BattleFinish, args).await
        };
        handle report(ctx, req) => {
            let player = ctx.player();
            let args = partner_args(&ctx, req.activity_id, Some(req.reasons.into()));
            player.execute(MultiplayV3 { action: Action::Report, args }).await
        };
        handle settle_like(ctx, req) => {
            let now = ctx.clock.server_time_seconds();
            let args = partner_args(&ctx, req.activity_id, None);
            update_and_deliver(&ctx, now, Action::SettleLike, args).await
        };
    }

    fn partner_args(ctx: &PostContext<'_>, activity: String, reasons: Option<Value>) -> Value {
        let scene_id = ctx
            .state
            .multiplay_v3
            .finish_battle(&ctx.uid, &activity)
            .map(|finish| finish.battle.scene_id);
        let mut args = json!({"activityId": activity, "sceneId": scene_id});
        if let Some(reasons) = reasons {
            args["reasons"] = reasons;
        }
        args
    }

    async fn update_and_deliver(
        ctx: &PostContext<'_>,
        now: i64,
        action: Action,
        args: Value,
    ) -> PlayerResponse {
        let out = command(&ctx.state, &ctx.uid, now, action, args).await;
        if matches!(out, Some(Ok(_)))
            && social::social_drain(&ctx.state, &ctx.uid, now)
                .await
                .is_err()
        {
            tracing::warn!(uid = %ctx.uid, "multiplay V3 social delivery deferred");
        }
        shard_reply(out, 200)
    }

    async fn command(
        state: &ServerState,
        uid: &str,
        now: i64,
        action: Action,
        args: Value,
    ) -> Option<ShardResult> {
        send_to_shard(state, uid, now, MultiplayV3 { action, args }).await
    }

    pub(super) async fn refresh_invites(
        state: &ServerState,
        uid: &str,
        activity: &str,
        now: i64,
    ) -> PlayerResponse {
        let args = json!({"activityId": activity});
        shard_reply(
            command(state, uid, now, Action::InviteRefresh, args).await,
            200,
        )
    }

    pub(super) async fn send_invite(
        state: &ServerState,
        uid: &str,
        activity: &str,
        target: Option<&str>,
        now: i64,
    ) -> PlayerResponse {
        let result = |code| {
            json_ok(dtnext_contract::response::invite_send_body(
                code,
                dtnext_contract::encode::EMPTY_DELTA,
            ))
        };
        let Some(target) = target.filter(|target| !target.is_empty() && *target != uid) else {
            return bad_request();
        };
        if !state.social.read(|social| social.has_friend(uid, target)) {
            return result(3);
        }
        let Some(team_id) = state.multiplay_v3.room_for_invite(uid, activity) else {
            return result(3);
        };
        if state.multiplay_v3.room_presence(target, activity).is_some() {
            return result(2);
        }
        let args = json!({"activityId": activity, "fromUid": uid, "teamId": team_id});
        #[derive(serde::Deserialize)]
        struct InviteReply {
            result: i64,
        }
        let out = command(state, target, now, Action::InviteReceive, args).await;
        match super::decode_reply::<InviteReply>(out, Some("invalid invite reply")) {
            Ok(reply) => result(reply.result),
            Err(response) => response,
        }
    }

    pub(super) async fn process_invite(
        state: &ServerState,
        uid: &str,
        activity: &str,
        request: &request::ProcessInviteRequest,
        now: i64,
    ) -> PlayerResponse {
        let (Some(from_uid), Some(index), Some(operate)) =
            (&request.from_uid, request.from_idx, request.operate)
        else {
            return bad_request();
        };
        let team_id = if operate == 1
            && state.social.read(|social| social.has_friend(uid, from_uid))
            && state.multiplay_v3.room_presence(uid, activity).is_none()
        {
            state.multiplay_v3.room_for_invite(from_uid, activity)
        } else {
            None
        };
        let args = json!({
            "activityId": activity,
            "fromUid": from_uid,
            "fromIdx": index,
            "operate": operate,
            "teamId": team_id,
        });
        shard_reply(
            command(state, uid, now, Action::InviteProcess, args).await,
            200,
        )
    }

    pub(super) async fn switch_invite_accept(
        state: &ServerState,
        uid: &str,
        activity: &str,
        operate: Option<i64>,
        now: i64,
    ) -> PlayerResponse {
        let Some(operate) = operate else {
            return bad_request();
        };
        let args = json!({"activityId": activity, "operate": operate});
        shard_reply(
            command(state, uid, now, Action::InviteSwitch, args).await,
            200,
        )
    }
}

pub(super) mod multiplay_verify2 {
    use super::lobby::{Lobby::Verify2, Request};
    use dtnext_rules::multiplay_verify2::Action;
    use dtnext_shard::player_ops::multiplay::MultiplayVerify2;

    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;

    super::lobby::lobby_commands! {
        multiplay_verify2 => Verify2(MultiplayVerify2);
        handle battle_finish(ctx, req) => {
            let player = ctx.player();
            let args = Verify2.finish_args(&ctx, &req.activity_id);
            player.execute(MultiplayVerify2 { action: Action::BattleFinish, args }).await
        };
    }
}
