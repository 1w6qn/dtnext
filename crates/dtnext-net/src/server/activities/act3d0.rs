use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act3D0, Act3D0Command, Act3D0GachaInfo};

crate::bindings::player_commands! {
    get_gacha_info(req: request::Act3D0GachaInfoRequest) =>
        Act3D0GachaInfo { activity_id: req.activity_id };
    select_faction(req: request::Act3D0SelectFactionRequest) => Act3D0 {
        activity_id: req.activity_id,
        command: Act3D0Command::SelectFaction { faction: req.faction },
    };
    get_milestone_reward(req: request::Act3D0MileStoneRequest) => Act3D0 {
        activity_id: req.activity_id,
        command: Act3D0Command::ClaimMilestone { reward_id: req.reward_id },
    };
    gacha(req: request::Act3D0GachaRequest) => Act3D0 {
        activity_id: req.activity_id,
        command: Act3D0Command::Draw { pool_id: req.pool_id, count: req.count },
    };
}
