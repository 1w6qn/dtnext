use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{StoryCollectionLegacy, StoryCollectionLegacyCommand};

pub(crate) async fn get_reward(
    ctx: PostContext<'_>,
    req: request::Act4D0MileStoneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(StoryCollectionLegacy {
            activity_id: req.activity_id,
            command: StoryCollectionLegacyCommand::ClaimReward { reward_id: req.reward_id },
        })
        .await
}

pub(crate) async fn unlock_story(
    ctx: PostContext<'_>,
    req: request::Act4D0UnlockStoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(StoryCollectionLegacy {
            activity_id: req.activity_id,
            command: StoryCollectionLegacyCommand::UnlockStory { reward_id: req.reward_id },
        })
        .await
}

pub(crate) async fn finish_story(
    ctx: PostContext<'_>,
    req: request::Act4D0FinishStoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(StoryCollectionLegacy {
            activity_id: req.activity_id,
            command: StoryCollectionLegacyCommand::FinishStory { story_id: req.story_id },
        })
        .await
}
