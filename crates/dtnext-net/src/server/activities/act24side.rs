use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{Act24Side, Act24SideCommand};

crate::bindings::scoped_commands! {
    Act24Side(req) { activity_id: req.activity_id, command } {
        eat: Act24SideEatRequest => Act24SideCommand::Eat { meal: req.meal };
        set_tool: Act24SideSetToolRequest => Act24SideCommand::SetTool { tools: req.tools };
        get_hunt_collect_rewards: Act24sideGetHuntWikiRewardRequest =>
            Act24SideCommand::GetHuntCollectRewards;
    }
}

crate::bindings::player_commands! {
    alchemy(req: request::Act24SideAlchemyRequest) prepare {
        let Ok(items) = serde_json::from_value(req.items) else {
            return bad_request();
        };
    } => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::Alchemy { gacha_box: req.gacha_box, items },
    };
    battle_start(req: request::Act24sideBattleStartRequest, start_battle_with_assist(assist)) => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::BattleStart {
            stage_id: req.stage_id,
            use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
            squad: req.squad,
            assist_friend: assist.assist_friend,
            provider_uid: assist.provider_uid,
            provider_is_friend: assist.provider_is_friend,
            is_replay: req.is_replay.unwrap_or(false),
        },
    };
    battle_finish(req: request::Act24sideBattleFinishRequest, finish_battle("act24side")) => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::BattleFinish {
            data: req.data,
            battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
        },
    };
}
