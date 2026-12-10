use dtnext_rules::story_collection::legacy;

use super::{ShardError, ShardResult, ShardWorker, persist, response};
use crate::player_ops::activity::StoryCollectionLegacyCommand;

impl ShardWorker {
    pub(super) fn story_collection_legacy(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: StoryCollectionLegacyCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_STORY_COLLECTION,
            |player, package| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("故事集内容包不可用"))?;
                let state = &mut player.player;
                let body = match command {
                    StoryCollectionLegacyCommand::ClaimReward { reward_id } => {
                        let reward =
                            legacy::claim_reward(state, package, now, activity_id, &reward_id)?;
                        let reward = serde_json::to_vec(&reward).map_err(json_error)?;
                        let delta = player.take_delta_part();
                        response::story_collection_legacy_get_reward_body(&reward, delta.as_bytes())
                    }
                    StoryCollectionLegacyCommand::UnlockStory { reward_id } => {
                        let story =
                            legacy::unlock_story(state, package, now, activity_id, &reward_id)?;
                        let story = serde_json::to_vec(&story).map_err(json_error)?;
                        let delta = player.take_delta_part();
                        response::story_collection_legacy_unlock_story_body(
                            &story,
                            delta.as_bytes(),
                        )
                    }
                    StoryCollectionLegacyCommand::FinishStory { story_id } => {
                        legacy::finish_story(state, package, now, activity_id, &story_id)?;
                        let delta = player.take_delta_part();
                        response::story_collection_legacy_finish_story_body(delta.as_bytes())
                    }
                };
                Self::tower_bytes(body)
            },
        )
    }
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
