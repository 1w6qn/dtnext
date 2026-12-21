use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act42D0, Act42D0Command};

crate::bindings::player_commands! {
    battle_start(req: request::Act42D0NormalBattleStartRequest, execute_with_assist(assist_friend)) => Act42D0 {
        activity_id: req.act_id,
        command: Act42D0Command::Start {
            stage_id: req.stage_id,
            challenge: false,
            buffs: req.buffs.unwrap_or_default(),
            squad: req.squad,
            assist_friend,
        },
    };
    challenge_start(req: request::Act42D0ChallengeBattleStartRequest, execute_with_assist(assist_friend)) =>
        Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Start {
                stage_id: req.stage_id,
                challenge: true,
                buffs: Vec::new(),
                squad: req.squad,
                assist_friend,
            },
        };
    battle_finish(req: request::Act42D0NormalBattleFinishRequest) prepare {
        if !req.battle_data.is_object() {
            return bad_request();
        }
    } => Act42D0 {
        activity_id: req.act_id,
        command: Act42D0Command::Finish {
            challenge: false,
            data: req.data,
            battle_data: req.battle_data,
        },
    };
    challenge_finish(req: request::Act42D0ChallengeBattleFinishRequest) prepare {
        if !req.battle_data.is_object() {
            return bad_request();
        }
    } => Act42D0 {
        activity_id: req.act_id,
        command: Act42D0Command::Finish {
            challenge: true,
            data: req.data,
            battle_data: req.battle_data,
        },
    };
    recv_milestone(req: request::Act42D0RecvMilestoneRequest) => Act42D0 {
        activity_id: req.act_id,
        command: Act42D0Command::Claim { milestones: req.milestones },
    };
}
