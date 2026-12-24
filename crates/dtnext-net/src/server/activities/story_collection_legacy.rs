use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{StoryCollectionLegacy, StoryCollectionLegacyCommand};

crate::bindings::scoped_commands! {
    StoryCollectionLegacy(req) { activity_id: req.activity_id, command } {
        get_reward: Act4D0MileStoneRequest =>
            StoryCollectionLegacyCommand::ClaimReward { reward_id: req.reward_id };
        unlock_story: Act4D0UnlockStoryRequest =>
            StoryCollectionLegacyCommand::UnlockStory { reward_id: req.reward_id };
        finish_story: Act4D0FinishStoryRequest =>
            StoryCollectionLegacyCommand::FinishStory { story_id: req.story_id };
    }
}
