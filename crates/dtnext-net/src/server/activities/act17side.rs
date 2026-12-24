use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act17Side, Act17SideCommand as Command, Act17SideTechBranch,
};

crate::bindings::scoped_commands! {
    contract act17side => Act17Side(req) { group_id: req.group_id, command } {
        deep_sea_place => Command::Discover { place: req.place_id };
        deep_sea_node =>
            Command::Node { place: req.place_id, node: req.node_id };
        deep_sea_story =>
            Command::Story { place: req.place_id, node: req.node_id, story: req.story_key };
        deep_sea_treasure =>
            Command::Treasure { place: req.place_id, node: req.node_id, treasure: req.treasure_id };
        deep_sea_tech_tree_unlock =>
            Command::UnlockTech { place: req.place_id, node: req.node_id, tech: req.tech_tree_id };
        deep_sea_tech_tree_active =>
            Command::ActivateTech { tech: req.tech_tree_id };
        deep_sea_event =>
            Command::Event { place: req.place_id, node: req.node_id, event: req.event_id };
    }
}

crate::bindings::player_commands! {
    deep_sea_choice(req: request::DeepSeaSelectChoiceRequest) prepare {
        let Ok(index) = usize::try_from(req.choice_idx) else {
            return bad_request();
        };
    } => Act17Side {
        group_id: req.group_id,
        command: Command::Choice { place: req.place_id, node: req.node_id, index },
    };
    deep_sea_branch(req: request::DeepSeaChangeTechBranchRequest) prepare {
        let Ok(branches) = serde_json::from_value::<Vec<Act17SideTechBranch>>(req.branches) else {
            return bad_request();
        };
    } => Act17Side { group_id: req.group_id, command: Command::Branches { branches } };
}
