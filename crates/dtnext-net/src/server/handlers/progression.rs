use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

crate::bindings::player_commands! {
    confirm_share_mission(req: request::ConfirmShareMissionRequest) =>
        player_ops::profile::ConfirmShareMission {
            share_mission_id: req.share_mission_id,
        };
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

crate::bindings::player_commands! {
    quest_unlock_hide_stage(req: request::HiddenStageUnlockRequest) =>
        player_ops::mainline::UnlockHideStage {
            stage_id: req.stage_id,
        };
    quest_finish_story_stage(req: request::SpecialStoryStageRewardRequest) =>
        player_ops::mainline::FinishStoryStage {
            stage_id: req.stage_id,
        };
    quest_get_cow_level_reward(req: request::SpecialStoryStageRewardRequest) =>
        player_ops::mainline::GetCowLevelReward {
            stage_id: req.stage_id,
        };
    quest_get_mainline_record_rewards(req: request::ZoneRecordRewardRequest) =>
        player_ops::mainline::GetMainlineRecordRewards {
            stage_ids: req.stage_id,
        };
    quest_get_mainline_cache(_: request::GetMainlineCacheRequest) =>
        player_ops::mainline::GetMainlineCache {};
    quest_edit_stage_six_star_tag(req: request::EditStageSixStarTagRequest) =>
        player_ops::mainline::EditStageSixStarTag {
            stage_id: req.stage_id,
            selected: req.selected,
        };
    quest_confirm_six_star_reward(req: request::ConfirmSixStarRewardRequest) =>
        player_ops::mainline::ConfirmSixStarReward {
            group_id: req.group_id,
            reward_ids: req.reward_ids,
        };
    medal_reward_medal(req: request::GetRewardMedalRequest) =>
        player_ops::collection::MedalReward {
            medal_id: req.medal_id,
            group: req.group,
        };
    medal_set_custom_data(req: request::MedalSetCustomDataRequest) =>
        player_ops::collection::MedalSetCustomData {
            index: req.index,
            data: req.data,
        };
    cg_get_collection(_: request::CGGalleryGetFavouriteRequest) =>
        player_ops::collection::CgGetCollection {};
    cg_add_collection(req: request::CGGalleryAddFavouriteRequest) =>
        player_ops::collection::CgAddCollection { cg_id: req.cg_id };
    cg_remove_collection(req: request::CGGalleryRemoveFavouriteRequest) =>
        player_ops::collection::CgRemoveCollection { cg_id: req.cg_id };
    mainline_clue_unlock(req: request::Anniv7thUnlockClueRequest) =>
        player_ops::collection::MainlineClueUnlock { clue_id: req.id };
    mainline_clue_read(req: request::Anniv7thReadClueRequest) =>
        player_ops::collection::MainlineClueRead { clue_id: req.id };
    mainline_clue_rewards(req: request::Anniv7thGetRewardsRequest) =>
        player_ops::collection::MainlineClueRewards { ids: req.ids };
    storyreview_mark_acce_known(_: request::MarkStoryAcceKnownRequest) =>
        player_ops::collection::StoryReviewMarkAcceKnown {};
    storyreview_read_story(req: request::ReadStoryRequest) =>
        player_ops::collection::StoryReviewRead {
            story_id: req.story_id,
        };
    storyreview_unlock_story_by_coin(req: request::UnlockReviewByCoinRequest) =>
        player_ops::collection::StoryReviewUnlock {
            story_id: req.story_id,
        };
    storyreview_reward_group(req: request::StoryReviewRewardRequest) =>
        player_ops::collection::StoryReviewRewardGroup {
            group_id: req.group_id,
        };
    storyreview_trail_reward(req: request::StoryReviewGetTrialRewardRequest) =>
        player_ops::collection::StoryReviewTrailReward {
            group_id: req.group_id,
            reward_ids: req.reward_id_list,
        };
    story_finish_story(req: request::FinishStoryRequest) => player_ops::collection::FinishStory {
        story_id: req.story_id,
    };
    get_break_reward(req: request::CampaignConfirmBreakRewardRequest) =>
        player_ops::campaign::CampaignBreakReward {
            stage_id: req.stage_id,
            index_list: req.index_list.unwrap_or_default(),
        };
    get_ex_mission_reward(req: request::CampaignGetCommonMissionRewardRequest) =>
        player_ops::campaign::CampaignExMissionReward { mission_id: req.id };
    confirm_mission(req: request::ConfirmMissionRequest) => player_ops::mission::ConfirmMission {
        mission_id: req.mission_id,
    };
    confirm_mission_list(req: request::ConfirmMissionListRequest) =>
        player_ops::mission::ConfirmMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
        };
    auto_confirm_missions(req: request::AutoConfirmMissionsRequest) =>
        player_ops::mission::AutoConfirmMissions {
            mission_type: req.mission_type,
        };
    confirm_mission_group(req: request::ConfirmMissionGroupRequest) =>
        player_ops::mission::ConfirmMissionGroup {
            mission_group_id: req.mission_group_id,
        };
    confirm_multi_group_mission_list(req: request::TemplateActivityConfirmMissionRequest) =>
        player_ops::mission::ConfirmMultiGroupMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
            mission_group_ids: req.mission_group_ids.unwrap_or_default(),
        };
    exchange_mission_rewards(req: request::ExchangeMissionRewardsRequest) =>
        player_ops::mission::ExchangeMissionRewards {
            target_rewards_id: req.target_rewards_id,
        };
    retro_unlock_block(req: request::RetroUnlockRetroBlockRequest) =>
        player_ops::collection::RetroUnlockBlock {
            retro_id: req.retro_id,
        };
    retro_trail_reward(req: request::RetroTrailRewardRequest) =>
        player_ops::collection::RetroTrailReward {
            retro_id: req.retro_id,
            reward_id: req.reward_id,
        };
    retro_pass_reward(req: request::RetroGetPassRewardRequest) =>
        player_ops::collection::RetroPassReward {
            retro_id: req.retro_id,
            activity_id: req.activity_id,
        };
}
