use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

pub(crate) async fn confirm_share_mission(
    ctx: PostContext<'_>,
    req: request::ConfirmShareMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::ConfirmShareMission {
            share_mission_id: req.share_mission_id,
        })
        .await
}

pub(crate) async fn quest_squad_formation(
    ctx: PostContext<'_>,
    req: request::SquadFormationRequest,
) -> PlayerResponse {
    let Some(squad_id) = req
        .squad_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<i64>().ok())
    else {
        return bad_request();
    };

    let slots = req.slots;
    ctx.player()
        .execute(player_ops::operators::SquadFormation { squad_id, slots })
        .await
}

pub(crate) async fn quest_change_squad_name(
    ctx: PostContext<'_>,
    req: request::SquadRenameRequest,
) -> PlayerResponse {
    let Some(squad_id) = req
        .squad_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<i64>().ok())
    else {
        return bad_request();
    };

    let name = req.name;
    ctx.player()
        .execute(player_ops::operators::ChangeSquadName { squad_id, name })
        .await
}

pub(crate) async fn quest_unlock_stage_fog(
    ctx: PostContext<'_>,
    req: request::UnlockStageFog,
) -> PlayerResponse {
    if matches!(
        req.stage_id.as_str(),
        "act12side_s01" | "act12side_s02" | "act12side_s03" | "act12side_s04"
    ) {
        return ctx
            .player()
            .execute(Act12SideCommand::UnlockFog {
                stage_id: req.stage_id,
            })
            .await;
    }
    ctx.player()
        .execute(player_ops::mainline::UnlockStageFog {
            stage_id: req.stage_id,
        })
        .await
}

pub(crate) async fn quest_unlock_hide_stage(
    ctx: PostContext<'_>,
    req: request::HiddenStageUnlockRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::UnlockHideStage {
            stage_id: req.stage_id,
        })
        .await
}

pub(crate) async fn quest_finish_story_stage(
    ctx: PostContext<'_>,
    req: request::SpecialStoryStageRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::FinishStoryStage {
            stage_id: req.stage_id,
        })
        .await
}

pub(crate) async fn quest_get_cow_level_reward(
    ctx: PostContext<'_>,
    req: request::SpecialStoryStageRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::GetCowLevelReward {
            stage_id: req.stage_id,
        })
        .await
}

pub(crate) async fn quest_get_mainline_record_rewards(
    ctx: PostContext<'_>,
    req: request::ZoneRecordRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::GetMainlineRecordRewards {
            stage_ids: req.stage_id,
        })
        .await
}

pub(crate) async fn quest_get_mainline_cache(
    ctx: PostContext<'_>,
    _: request::GetMainlineCacheRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::GetMainlineCache {})
        .await
}

pub(crate) async fn quest_edit_stage_six_star_tag(
    ctx: PostContext<'_>,
    req: request::EditStageSixStarTagRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::EditStageSixStarTag {
            stage_id: req.stage_id,
            selected: req.selected,
        })
        .await
}

pub(crate) async fn quest_confirm_six_star_reward(
    ctx: PostContext<'_>,
    req: request::ConfirmSixStarRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mainline::ConfirmSixStarReward {
            group_id: req.group_id,
            reward_ids: req.reward_ids,
        })
        .await
}

pub(crate) async fn medal_reward_medal(
    ctx: PostContext<'_>,
    req: request::GetRewardMedalRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::MedalReward {
            medal_id: req.medal_id,
            group: req.group,
        })
        .await
}

pub(crate) async fn medal_set_custom_data(
    ctx: PostContext<'_>,
    req: request::MedalSetCustomDataRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::MedalSetCustomData {
            index: req.index,
            data: req.data,
        })
        .await
}

pub(crate) async fn cg_get_collection(
    ctx: PostContext<'_>,
    _: request::CGGalleryGetFavouriteRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::CgGetCollection {})
        .await
}

pub(crate) async fn cg_add_collection(
    ctx: PostContext<'_>,
    req: request::CGGalleryAddFavouriteRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::CgAddCollection { cg_id: req.cg_id })
        .await
}

pub(crate) async fn cg_remove_collection(
    ctx: PostContext<'_>,
    req: request::CGGalleryRemoveFavouriteRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::CgRemoveCollection { cg_id: req.cg_id })
        .await
}

pub(crate) async fn mainline_clue_unlock(
    ctx: PostContext<'_>,
    req: request::Anniv7thUnlockClueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::MainlineClueUnlock { clue_id: req.id })
        .await
}

pub(crate) async fn mainline_clue_read(
    ctx: PostContext<'_>,
    req: request::Anniv7thReadClueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::MainlineClueRead { clue_id: req.id })
        .await
}

pub(crate) async fn mainline_clue_rewards(
    ctx: PostContext<'_>,
    req: request::Anniv7thGetRewardsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::MainlineClueRewards { ids: req.ids })
        .await
}

pub(crate) async fn storyreview_mark_acce_known(
    ctx: PostContext<'_>,
    _: request::MarkStoryAcceKnownRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::StoryReviewMarkAcceKnown {})
        .await
}

pub(crate) async fn storyreview_read_story(
    ctx: PostContext<'_>,
    req: request::ReadStoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::StoryReviewRead {
            story_id: req.story_id,
        })
        .await
}

pub(crate) async fn storyreview_unlock_story_by_coin(
    ctx: PostContext<'_>,
    req: request::UnlockReviewByCoinRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::StoryReviewUnlock {
            story_id: req.story_id,
        })
        .await
}

pub(crate) async fn storyreview_reward_group(
    ctx: PostContext<'_>,
    req: request::StoryReviewRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::StoryReviewRewardGroup {
            group_id: req.group_id,
        })
        .await
}

pub(crate) async fn storyreview_trail_reward(
    ctx: PostContext<'_>,
    req: request::StoryReviewGetTrialRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::StoryReviewTrailReward {
            group_id: req.group_id,
            reward_ids: req.reward_id_list,
        })
        .await
}

pub(crate) async fn story_finish_story(
    ctx: PostContext<'_>,
    req: request::FinishStoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::FinishStory {
            story_id: req.story_id,
        })
        .await
}

pub(crate) async fn get_break_reward(
    ctx: PostContext<'_>,
    req: request::CampaignConfirmBreakRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::campaign::CampaignBreakReward {
            stage_id: req.stage_id,
            index_list: req.index_list.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn get_ex_mission_reward(
    ctx: PostContext<'_>,
    req: request::CampaignGetCommonMissionRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::campaign::CampaignExMissionReward { mission_id: req.id })
        .await
}

pub(crate) async fn confirm_mission(
    ctx: PostContext<'_>,
    req: request::ConfirmMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::ConfirmMission {
            mission_id: req.mission_id,
        })
        .await
}

pub(crate) async fn confirm_mission_list(
    ctx: PostContext<'_>,
    req: request::ConfirmMissionListRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::ConfirmMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn auto_confirm_missions(
    ctx: PostContext<'_>,
    req: request::AutoConfirmMissionsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::AutoConfirmMissions {
            mission_type: req.mission_type,
        })
        .await
}

pub(crate) async fn confirm_mission_group(
    ctx: PostContext<'_>,
    req: request::ConfirmMissionGroupRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::ConfirmMissionGroup {
            mission_group_id: req.mission_group_id,
        })
        .await
}

pub(crate) async fn confirm_multi_group_mission_list(
    ctx: PostContext<'_>,
    req: request::TemplateActivityConfirmMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::ConfirmMultiGroupMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
            mission_group_ids: req.mission_group_ids.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn exchange_mission_rewards(
    ctx: PostContext<'_>,
    req: request::ExchangeMissionRewardsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mission::ExchangeMissionRewards {
            target_rewards_id: req.target_rewards_id,
        })
        .await
}

pub(crate) async fn retro_unlock_block(
    ctx: PostContext<'_>,
    req: request::RetroUnlockRetroBlockRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::RetroUnlockBlock {
            retro_id: req.retro_id,
        })
        .await
}

pub(crate) async fn retro_trail_reward(
    ctx: PostContext<'_>,
    req: request::RetroTrailRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::RetroTrailReward {
            retro_id: req.retro_id,
            reward_id: req.reward_id,
        })
        .await
}

pub(crate) async fn retro_pass_reward(
    ctx: PostContext<'_>,
    req: request::RetroGetPassRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::RetroPassReward {
            retro_id: req.retro_id,
            activity_id: req.activity_id,
        })
        .await
}
