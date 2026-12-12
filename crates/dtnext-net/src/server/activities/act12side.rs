use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

crate::bindings::player_commands! {
    activity_try_get_charm_first_reward(req: request::GetCharmFirstRewardRequest) =>
        Act12SideCommand::FirstReward { activity_id: req.activity_id };
    activity_recycle_charms(req: request::RecycleCharmsRequest) =>
        Act12SideCommand::Recycle { activity_id: req.activity_id };
    charm_set_squad(req: request::CharmSetSquadRequest) => Act12SideCommand::SetSquad { squad: req.squad };
}
