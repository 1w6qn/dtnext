use dtnext_contract::encode::{body, Part};
use dtnext_contract::{request, response};
use dtnext_rules::act17side::{self, Action, Command, Outcome};
use dtnext_shard::player_ops::side_story::ACT17SIDE_UPDATE;
use dtnext_shard::PlayerUpdate;
use serde_json::{json, to_vec};

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};

const UPDATE: PlayerUpdate<Command, Outcome> =
    PlayerUpdate::new(ACT17SIDE_UPDATE, act17side::apply, encode);

crate::bindings::player_commands! {
    deep_sea_place(req: request::DeepSeaDiscoverPlaceRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Discover { place: req.place_id },
    });
    deep_sea_node(req: request::DeepSeaActivateNodeRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Node { place: req.place_id, node: req.node_id },
    });
    deep_sea_story(req: request::DeepSeaCompleteStoryRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Story { place: req.place_id, node: req.node_id, story: req.story_key },
    });
    deep_sea_treasure(req: request::DeepSeaOpenTreasureRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Treasure { place: req.place_id, node: req.node_id, treasure: req.treasure_id },
    });
    deep_sea_tech_tree_unlock(req: request::DeepSeaUnlockTechTreeRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::UnlockTech { place: req.place_id, node: req.node_id, tech: req.tech_tree_id },
    });
    deep_sea_tech_tree_active(req: request::DeepSeaActiveTechTreeRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::ActivateTech { tech: req.tech_tree_id },
    });
    deep_sea_event(req: request::DeepSeaReadEventRequest) => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Event { place: req.place_id, node: req.node_id, event: req.event_id },
    });
    deep_sea_choice(req: request::DeepSeaSelectChoiceRequest) prepare {
        let Ok(index) = usize::try_from(req.choice_idx) else {
            return bad_request();
        };
    } => UPDATE.bind(Command {
        group_id: req.group_id,
        action: Action::Choice { place: req.place_id, node: req.node_id, index },
    });
    deep_sea_branch(req: request::DeepSeaChangeTechBranchRequest) prepare {
        let Ok(branches) = serde_json::from_value(req.branches) else {
            return bad_request();
        };
    } => UPDATE.bind(Command { group_id: req.group_id, action: Action::Branches { branches } });
}

fn encode(outcome: Outcome, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    Ok(match outcome {
        Outcome::Treasure(items) => response::deep_sea_treasure_body(&to_vec(&items)?, delta),
        Outcome::Progress { landmark } => {
            let push = landmark.map(|landmark| {
                json!([{"path": "deepSeaLandmark", "payload": {"landmarkId": landmark}}])
                    .to_string()
            });
            body(&[
                ("pushMessage", Part::OptionalJson(push.as_deref().map(str::as_bytes))),
                ("playerDataDelta", Part::Delta(delta)),
            ])
        }
    })
}
