use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act3D0, Act3D0Command, Act3D0GachaInfo};

crate::bindings::scoped_commands! {
    Act3D0(req) { activity_id: req.activity_id, command } {
        select_faction: Act3D0SelectFactionRequest =>
            Act3D0Command::SelectFaction { faction: req.faction };
        get_milestone_reward: Act3D0MileStoneRequest =>
            Act3D0Command::ClaimMilestone { reward_id: req.reward_id };
        gacha: Act3D0GachaRequest => Act3D0Command::Draw { pool_id: req.pool_id, count: req.count };
    }
}

crate::bindings::player_commands! {
    get_gacha_info(request::Act3D0GachaInfoRequest => Act3D0GachaInfo { activity_id });
}
