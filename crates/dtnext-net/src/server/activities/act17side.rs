use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act17Side, Act17SideCommand as Command, Act17SideTechBranch,
};

crate::bindings::player_commands! {
    deep_sea_place(req: request::DeepSeaDiscoverPlaceRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::Discover { place: req.place_id },
    };
    deep_sea_node(req: request::DeepSeaActivateNodeRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::Node { place: req.place_id, node: req.node_id },
    };
    deep_sea_story(req: request::DeepSeaCompleteStoryRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::Story { place: req.place_id, node: req.node_id, story: req.story_key },
    };
    deep_sea_treasure(req: request::DeepSeaOpenTreasureRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::Treasure {
            place: req.place_id,
            node: req.node_id,
            treasure: req.treasure_id,
        },
    };
    deep_sea_tech_tree_unlock(req: request::DeepSeaUnlockTechTreeRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::UnlockTech {
            place: req.place_id,
            node: req.node_id,
            tech: req.tech_tree_id,
        },
    };
    deep_sea_tech_tree_active(req: request::DeepSeaActiveTechTreeRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::ActivateTech { tech: req.tech_tree_id },
    };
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

crate::bindings::player_commands! {
    deep_sea_event(req: request::DeepSeaReadEventRequest) => Act17Side {
        group_id: req.group_id,
        command: Command::Event { place: req.place_id, node: req.node_id, event: req.event_id },
    };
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
