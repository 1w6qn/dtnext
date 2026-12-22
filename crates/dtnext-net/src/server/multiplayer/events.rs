pub(super) mod football {
    use dtnext_contract::request;
    use dtnext_shard::player_ops::football::{Football, FootballCommand};

    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, start_battle_assist, PostContext};

    crate::bindings::player_commands! {
        battle_start(req: request::FootballBattleStartRequest) prepare {
            let assist_friend = start_battle_assist(&req.assist_friend);
            if !req.assist_friend.is_null() && assist_friend.is_none() {
                return bad_request();
            }
            let command = FootballCommand::Start {
                stage_id: req.stage_id,
                squad: req.squad,
                assist_friend,
            };
        } => Football {
            activity_id: req.activity_id,
            command,
        };
        battle_finish(req: request::FootballBattleFinishRequest) prepare {
            let command = FootballCommand::Finish {
                data: req.data,
                battle_data: req.battle_data,
            };
        } => Football {
            activity_id: req.activity_id,
            command,
        };
    }
}

pub(super) mod interlock {
    use dtnext_contract::request;
    use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};
    use serde_json::Value;

    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};

    crate::bindings::scoped_commands! {
        Interlock(req) { activity_id: req.activity_id, command } {
            milestone: Act1LockGetMilestoneRequest => InterlockCommand::Claim { milestone_id: Some(req.mid) };
            milestone_batch: Act1LockGetMilestoneBatchRequest =>
                InterlockCommand::Claim { milestone_id: None };
            refresh_squad: Act1LockRefreshSquadRequest =>
                InterlockCommand::RefreshSquad { stage_id: req.stage_id };
            set_squad: Act1LockSetSquadRequest =>
                InterlockCommand::SetSquad { stage_id: req.stage_id, squad: req.squad };
            set_defend: Act1LockSetDefendRequest =>
                InterlockCommand::SetDefend { stage_id: req.stage_id, is_defend: req.is_defend };
            battle_start: Act1LockInterlockBattleStartRequest => InterlockCommand::Start {
                stage_id: req.stage_id,
                use_special: req.use_special.unwrap_or_default(),
                practice: false,
                replay: false,
                final_trial: false,
            };
            final_battle_start: Act1LockFinalBattleStartRequest => InterlockCommand::Start {
                stage_id: req.stage_id,
                use_special: req.use_special.unwrap_or_default(),
                practice: req.use_practice_ticket.unwrap_or_default(),
                replay: req.is_replay.unwrap_or_default(),
                final_trial: true,
            };
        }
    }

    pub(crate) async fn battle_finish(
        ctx: PostContext<'_>,
        req: request::Act1LockInterlockBattleFinishRequest,
    ) -> PlayerResponse {
        finish(ctx, req.activity_id, req.data, req.battle_data, false).await
    }

    pub(crate) async fn final_battle_finish(
        ctx: PostContext<'_>,
        req: request::Act1LockFinalBattleFinishRequest,
    ) -> PlayerResponse {
        finish(ctx, req.activity_id, req.data, req.battle_data, true).await
    }

    async fn finish(
        ctx: PostContext<'_>,
        activity_id: String,
        data: Option<String>,
        battle_data: Value,
        final_trial: bool,
    ) -> PlayerResponse {
        let battle_data = match battle_data {
            Value::Null => None,
            data @ Value::Object(_) => Some(data),
            _ => return bad_request(),
        };
        let command = InterlockCommand::Finish {
            data: data.unwrap_or_default(),
            battle_data,
            final_trial,
        };
        ctx.player()
            .execute(Interlock {
                activity_id,
                command,
            })
            .await
    }
}

pub(super) mod team_quest {
    use dtnext_contract::request;
    use dtnext_shard::player_ops::team_quest::{TeamQuest, TeamQuestCommand};

    use crate::bindings::PlayerResponse;
    use crate::server::{send_to_shard, shard_reply, PostContext};
    use crate::state::ServerState;

    crate::bindings::scoped_commands! {
        TeamQuest(req) { activity_id: req.activity_id, command } {
            refresh_info: TeamQuestRefreshInfoRequest => TeamQuestCommand::Refresh;
            confirm_mission_list: TeamQuestConfirmMissionListRequest =>
                TeamQuestCommand::Confirm { mission_ids: req.mission_ids };
            join_team: TeamQuestJoinTeamRequest => TeamQuestCommand::Join { team_id: req.team_id };
            leave_team: TeamQuestLeaveTeamRequest => TeamQuestCommand::Leave { operate: req.operate };
        }
    }

    pub(super) async fn send(
        state: &ServerState,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: TeamQuestCommand,
        status: u16,
    ) -> PlayerResponse {
        let out = send_to_shard(
            state,
            uid,
            now,
            TeamQuest {
                activity_id: activity_id.to_owned(),
                command,
            },
        )
        .await;
        shard_reply(out, status)
    }
}
