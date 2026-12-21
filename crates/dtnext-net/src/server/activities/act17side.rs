use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act17Side, Act17SideCommand as Command, Act17SideTechBranch,
};

crate::bindings::scoped_commands! {
    Act17Side(req) { group_id: req.group_id, command } {
        deep_sea_place: DeepSeaDiscoverPlaceRequest => Command::Discover { place: req.place_id };
        deep_sea_node: DeepSeaActivateNodeRequest =>
            Command::Node { place: req.place_id, node: req.node_id };
        deep_sea_story: DeepSeaCompleteStoryRequest =>
            Command::Story { place: req.place_id, node: req.node_id, story: req.story_key };
        deep_sea_treasure: DeepSeaOpenTreasureRequest =>
            Command::Treasure { place: req.place_id, node: req.node_id, treasure: req.treasure_id };
        deep_sea_tech_tree_unlock: DeepSeaUnlockTechTreeRequest =>
            Command::UnlockTech { place: req.place_id, node: req.node_id, tech: req.tech_tree_id };
        deep_sea_tech_tree_active: DeepSeaActiveTechTreeRequest =>
            Command::ActivateTech { tech: req.tech_tree_id };
        deep_sea_event: DeepSeaReadEventRequest =>
            Command::Event { place: req.place_id, node: req.node_id, event: req.event_id };
    }
}

pub(crate) async fn deep_sea_choice(
    ctx: PostContext<'_>,
    req: request::DeepSeaSelectChoiceRequest,
) -> PlayerResponse {
    let Ok(index) = usize::try_from(req.choice_idx) else {
        return bad_request();
    };
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Choice { place: req.place_id, node: req.node_id, index },
        })
        .await
}

pub(crate) async fn deep_sea_branch(
    ctx: PostContext<'_>,
    req: request::DeepSeaChangeTechBranchRequest,
) -> PlayerResponse {
    let Ok(branches) = serde_json::from_value::<Vec<Act17SideTechBranch>>(req.branches) else {
        return bad_request();
    };
    ctx.player()
        .execute(Act17Side { group_id: req.group_id, command: Command::Branches { branches } })
        .await
}
