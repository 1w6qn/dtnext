use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{StoryCollectionLegacy, StoryCollectionLegacyCommand};

crate::bindings::player_commands! {
    get_reward(req: request::Act4D0MileStoneRequest) => StoryCollectionLegacy {
        activity_id: req.activity_id,
        command: StoryCollectionLegacyCommand::ClaimReward { reward_id: req.reward_id },
    };
    unlock_story(req: request::Act4D0UnlockStoryRequest) => StoryCollectionLegacy {
        activity_id: req.activity_id,
        command: StoryCollectionLegacyCommand::UnlockStory { reward_id: req.reward_id },
    };
    finish_story(req: request::Act4D0FinishStoryRequest) => StoryCollectionLegacy {
        activity_id: req.activity_id,
        command: StoryCollectionLegacyCommand::FinishStory { story_id: req.story_id },
    };
}
