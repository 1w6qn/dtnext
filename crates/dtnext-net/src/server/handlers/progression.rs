use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

crate::bindings::forward_commands! {
    progression;
    [player_ops::profile] {
        confirm_share_mission,
    }
    [player_ops::mainline] {
        quest_unlock_hide_stage as UnlockHideStage,
        quest_finish_story_stage as FinishStoryStage,
        quest_get_cow_level_reward as GetCowLevelReward,
        quest_edit_stage_six_star_tag as EditStageSixStarTag,
        quest_confirm_six_star_reward as ConfirmSixStarReward,
    }
    [player_ops::collection] {
        medal_reward_medal as MedalReward, medal_set_custom_data, cg_add_collection,
        cg_remove_collection, mainline_clue_rewards, storyreview_read_story as StoryReviewRead,
        storyreview_unlock_story_by_coin as StoryReviewUnlock,
        storyreview_reward_group as StoryReviewRewardGroup, story_finish_story as FinishStory,
        retro_unlock_block, retro_trail_reward, retro_pass_reward,
    }
    [player_ops::mission] {
        confirm_mission, auto_confirm_missions, confirm_mission_group,
        exchange_mission_rewards,
    }
}

fn squad_id(raw: Option<&str>) -> Option<i64> {
    raw?.trim().parse().ok()
}

crate::bindings::player_commands! {
    quest_squad_formation(req: request::SquadFormationRequest) prepare {
        let Some(squad_id) = squad_id(req.squad_id.as_deref()) else {
            return bad_request();
        };
    } => player_ops::operators::SquadFormation { squad_id, slots: req.slots };
    quest_change_squad_name(req: request::SquadRenameRequest) prepare {
        let Some(squad_id) = squad_id(req.squad_id.as_deref()) else {
            return bad_request();
        };
    } => player_ops::operators::ChangeSquadName { squad_id, name: req.name };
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
    quest_get_mainline_record_rewards(req: request::ZoneRecordRewardRequest) =>
        player_ops::mainline::GetMainlineRecordRewards {
            stage_ids: req.stage_id,
        };
    quest_get_mainline_cache(_: request::GetMainlineCacheRequest) =>
        player_ops::mainline::GetMainlineCache {};
    cg_get_collection(_: request::CGGalleryGetFavouriteRequest) =>
        player_ops::collection::CgGetCollection {};
    mainline_clue_unlock(req: request::Anniv7thUnlockClueRequest) =>
        player_ops::collection::MainlineClueUnlock { clue_id: req.id };
    mainline_clue_read(req: request::Anniv7thReadClueRequest) =>
        player_ops::collection::MainlineClueRead { clue_id: req.id };
    storyreview_mark_acce_known(_: request::MarkStoryAcceKnownRequest) =>
        player_ops::collection::StoryReviewMarkAcceKnown {};
    storyreview_trail_reward(req: request::StoryReviewGetTrialRewardRequest) =>
        player_ops::collection::StoryReviewTrailReward {
            group_id: req.group_id,
            reward_ids: req.reward_id_list,
        };
    get_break_reward(req: request::CampaignConfirmBreakRewardRequest) =>
        player_ops::campaign::CampaignBreakReward {
            stage_id: req.stage_id,
            index_list: req.index_list.unwrap_or_default(),
        };
    get_ex_mission_reward(req: request::CampaignGetCommonMissionRewardRequest) =>
        player_ops::campaign::CampaignExMissionReward { mission_id: req.id };
    confirm_mission_list(req: request::ConfirmMissionListRequest) =>
        player_ops::mission::ConfirmMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
        };
    confirm_multi_group_mission_list(req: request::TemplateActivityConfirmMissionRequest) =>
        player_ops::mission::ConfirmMultiGroupMissionList {
            mission_ids: req.mission_ids.unwrap_or_default(),
            mission_group_ids: req.mission_group_ids.unwrap_or_default(),
        };
}
