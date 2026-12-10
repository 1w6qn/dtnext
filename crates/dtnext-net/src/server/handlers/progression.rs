use dtnext_shard::player_ops::side_story::Act12SideCommand;
use super::*;
use dtnext_contract::handler::Progression as Handler;
use dtnext_shard::player_ops;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::ConfirmShareMission => {
            let Ok(req) = dtnext_contract::request::ConfirmShareMissionRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::profile::ConfirmShareMission { share_mission_id: req.share_mission_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestSquadFormation => {
            let Some(req) = dtnext_contract::request::SquadFormationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(squad_id) = req
                .squad_id
                .as_deref()
                .and_then(|raw| raw.trim().parse::<i64>().ok())
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let slots = req.slots;
            let out = send_to_shard(&state, &uid, now, player_ops::operators::SquadFormation {
                squad_id,
                slots,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestChangeSquadName => {
            let Some(req) = dtnext_contract::request::SquadRenameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(squad_id) = req
                .squad_id
                .as_deref()
                .and_then(|raw| raw.trim().parse::<i64>().ok())
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let name = req.name;
            let out = send_to_shard(&state, &uid, now, player_ops::operators::ChangeSquadName {
                squad_id,
                name,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestUnlockStageFog => {
            let Ok(req) = dtnext_contract::request::UnlockStageFog::parse(&body) else {
                return Ok(bad_request());
            };
            if matches!(
                req.stage_id.as_str(),
                "act12side_s01" | "act12side_s02" | "act12side_s03" | "act12side_s04"
            ) {
                return activities::act12side::send_command(
                    &state,
                    &uid,
                    clock,
                    endpoint.status,
                    Act12SideCommand::UnlockFog {
                        stage_id: req.stage_id,
                    },
                )
                .await;
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mainline::UnlockStageFog { stage_id: req.stage_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestUnlockHideStage => {
            let Some(req) = dtnext_contract::request::HiddenStageUnlockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mainline::UnlockHideStage { stage_id: req.stage_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestFinishStoryStage => {
            let Some(req) =
                dtnext_contract::request::SpecialStoryStageRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mainline::FinishStoryStage { stage_id: req.stage_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetCowLevelReward => {
            let Some(req) = dtnext_contract::request::SpecialStoryStageRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mainline::GetCowLevelReward { stage_id: req.stage_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineRecordRewards => {
            let Some(req) =
                dtnext_contract::request::ZoneRecordRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mainline::GetMainlineRecordRewards { stage_ids: req.stage_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineCache => {
            let Some(_req) = dtnext_contract::request::GetMainlineCacheRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mainline::GetMainlineCache {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestEditStageSixStarTag => {
            let Some(req) =
                dtnext_contract::request::EditStageSixStarTagRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mainline::EditStageSixStarTag {
                stage_id: req.stage_id,
                selected: req.selected,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestConfirmSixStarReward => {
            let Some(req) =
                dtnext_contract::request::ConfirmSixStarRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mainline::ConfirmSixStarReward {
                group_id: req.group_id,
                reward_ids: req.reward_ids,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MedalRewardMedal => {
            let Some(req) = dtnext_contract::request::GetRewardMedalRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::MedalReward {
                medal_id: req.medal_id,
                group: req.group,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MedalSetCustomData => {
            let Some(req) = dtnext_contract::request::MedalSetCustomDataRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::collection::MedalSetCustomData {
                index: req.index,
                data: req.data,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgGetCollection => {
            if dtnext_contract::request::CGGalleryGetFavouriteRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::collection::CgGetCollection {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgAddCollection => {
            let Some(req) =
                dtnext_contract::request::CGGalleryAddFavouriteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::CgAddCollection { cg_id: req.cg_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgRemoveCollection => {
            let Some(req) =
                dtnext_contract::request::CGGalleryRemoveFavouriteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::CgRemoveCollection { cg_id: req.cg_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueUnlock => {
            let Some(req) =
                dtnext_contract::request::Anniv7thUnlockClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::MainlineClueUnlock { clue_id: req.id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueRead => {
            let Some(req) = dtnext_contract::request::Anniv7thReadClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::MainlineClueRead { clue_id: req.id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueRewards => {
            let Some(req) =
                dtnext_contract::request::Anniv7thGetRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::MainlineClueRewards { ids: req.ids },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewMarkAcceKnown => {
            if dtnext_contract::request::MarkStoryAcceKnownRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::StoryReviewMarkAcceKnown {})
                .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewReadStory => {
            let Some(req) = dtnext_contract::request::ReadStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::StoryReviewRead { story_id: req.story_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewUnlockStoryByCoin => {
            let Some(req) = dtnext_contract::request::UnlockReviewByCoinRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::StoryReviewUnlock { story_id: req.story_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewRewardGroup => {
            let Some(req) = dtnext_contract::request::StoryReviewRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::StoryReviewRewardGroup { group_id: req.group_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewTrailReward => {
            let Some(req) =
                dtnext_contract::request::StoryReviewGetTrialRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::StoryReviewTrailReward {
                group_id: req.group_id,
                reward_ids: req.reward_id_list,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryFinishStory => {
            let Some(req) = dtnext_contract::request::FinishStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::FinishStory { story_id: req.story_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::FifthAnnivArchiveEnter
        | Handler::FifthAnnivArchiveClaim
        | Handler::FifthAnnivExploreSingle
        | Handler::FifthAnnivExploreAll
        | Handler::FifthAnnivExploreInit
        | Handler::FifthAnnivExploreEvent
        | Handler::FifthAnnivExploreTarget
        | Handler::FifthAnnivExplorePass
        | Handler::FifthAnnivExploreSettle
        | Handler::FifthAnnivExploreGiveUp => {
            activities::fifth_anniv::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::GetBreakReward => {
            let Some(req) =
                dtnext_contract::request::CampaignConfirmBreakRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::campaign::CampaignBreakReward {
                stage_id: req.stage_id,
                index_list: req.index_list.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetExMissionReward => {
            let Some(req) =
                dtnext_contract::request::CampaignGetCommonMissionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::campaign::CampaignExMissionReward { mission_id: req.id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityConfirmMission
        | Handler::ActivityConfirmMissionGroup
        | Handler::ActivityConfirmMissionList => {
            activities::missions::dispatch(handler, &state, &uid, &body, clock, endpoint.status)
                .await
        }
        Handler::ActivityGetCollectionReward => {
            activities::missions::claim_collection_rewards(
                &state,
                &uid,
                &body,
                clock,
                endpoint.status,
            )
            .await
        }
        Handler::ConfirmMission => {
            let Some(req) = dtnext_contract::request::ConfirmMissionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mission::ConfirmMission { mission_id: req.mission_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionList => {
            let Some(req) = dtnext_contract::request::ConfirmMissionListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mission::ConfirmMissionList {
                mission_ids: req.mission_ids.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AutoConfirmMissions => {
            let Some(req) = dtnext_contract::request::AutoConfirmMissionsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mission::AutoConfirmMissions { mission_type: req.mission_type },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionGroup => {
            let Some(req) = dtnext_contract::request::ConfirmMissionGroupRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mission::ConfirmMissionGroup { mission_group_id: req.mission_group_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMultiGroupMissionList => {
            let Some(req) =
                dtnext_contract::request::TemplateActivityConfirmMissionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mission::ConfirmMultiGroupMissionList {
                mission_ids: req.mission_ids.unwrap_or_default(),
                mission_group_ids: req.mission_group_ids.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ExchangeMissionRewards => {
            let Some(req) =
                dtnext_contract::request::ExchangeMissionRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::mission::ExchangeMissionRewards { target_rewards_id: req.target_rewards_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroUnlockBlock => {
            let Some(req) =
                dtnext_contract::request::RetroUnlockRetroBlockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::collection::RetroUnlockBlock { retro_id: req.retro_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroTrailReward => {
            let Some(req) = dtnext_contract::request::RetroTrailRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::RetroTrailReward {
                retro_id: req.retro_id,
                reward_id: req.reward_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroPassReward => {
            let Some(req) = dtnext_contract::request::RetroGetPassRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::RetroPassReward {
                retro_id: req.retro_id,
                activity_id: req.activity_id,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
}
