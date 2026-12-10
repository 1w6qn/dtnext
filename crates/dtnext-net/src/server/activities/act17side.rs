use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act17Side, Act17SideCommand as Command, Act17SideTechBranch,
};

pub(crate) async fn deep_sea_place(
    ctx: PostContext<'_>,
    req: request::DeepSeaDiscoverPlaceRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Discover { place: req.place_id },
        })
        .await
}

pub(crate) async fn deep_sea_node(
    ctx: PostContext<'_>,
    req: request::DeepSeaActivateNodeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Node { place: req.place_id, node: req.node_id },
        })
        .await
}

pub(crate) async fn deep_sea_story(
    ctx: PostContext<'_>,
    req: request::DeepSeaCompleteStoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Story { place: req.place_id, node: req.node_id, story: req.story_key },
        })
        .await
}

pub(crate) async fn deep_sea_treasure(
    ctx: PostContext<'_>,
    req: request::DeepSeaOpenTreasureRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Treasure {
                place: req.place_id,
                node: req.node_id,
                treasure: req.treasure_id,
            },
        })
        .await
}

pub(crate) async fn deep_sea_tech_tree_unlock(
    ctx: PostContext<'_>,
    req: request::DeepSeaUnlockTechTreeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::UnlockTech {
                place: req.place_id,
                node: req.node_id,
                tech: req.tech_tree_id,
            },
        })
        .await
}

pub(crate) async fn deep_sea_tech_tree_active(
    ctx: PostContext<'_>,
    req: request::DeepSeaActiveTechTreeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::ActivateTech { tech: req.tech_tree_id },
        })
        .await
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

pub(crate) async fn deep_sea_event(
    ctx: PostContext<'_>,
    req: request::DeepSeaReadEventRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act17Side {
            group_id: req.group_id,
            command: Command::Event { place: req.place_id, node: req.node_id, event: req.event_id },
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
