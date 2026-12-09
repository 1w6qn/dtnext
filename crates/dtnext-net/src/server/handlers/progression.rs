use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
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
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmShareMission {
                uid: uid.clone(),
                now,
                share_mission_id: req.share_mission_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SquadFormation {
                uid: uid_for_shard,
                now,
                squad_id,
                slots,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSquadName {
                uid: uid_for_shard,
                now,
                squad_id,
                name,
                reply,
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
                    dtnext_shard::Act12SideCommand::UnlockFog {
                        stage_id: req.stage_id,
                    },
                )
                .await;
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockStageFog {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestUnlockHideStage => {
            let Some(req) = dtnext_contract::request::HiddenStageUnlockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockHideStage {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FinishStoryStage {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetCowLevelReward => {
            let Some(req) = dtnext_contract::request::SpecialStoryStageRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetCowLevelReward {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineRecordRewards => {
            let Some(req) =
                dtnext_contract::request::ZoneRecordRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::GetMainlineRecordRewards {
                    uid: uid_for_shard,
                    now,
                    stage_ids: req.stage_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineCache => {
            let Some(_req) = dtnext_contract::request::GetMainlineCacheRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetMainlineCache {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestEditStageSixStarTag => {
            let Some(req) =
                dtnext_contract::request::EditStageSixStarTagRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditStageSixStarTag {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                selected: req.selected,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmSixStarReward {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reward_ids: req.reward_ids,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MedalReward {
                uid: uid_for_shard,
                now,
                medal_id: req.medal_id,
                group: req.group,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MedalSetCustomData => {
            let Some(req) = dtnext_contract::request::MedalSetCustomDataRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MedalSetCustomData {
                uid: uid_for_shard,
                index: req.index,
                data: req.data,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgGetCollection => {
            if dtnext_contract::request::CGGalleryGetFavouriteRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgGetCollection {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgAddCollection => {
            let Some(req) =
                dtnext_contract::request::CGGalleryAddFavouriteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgAddCollection {
                uid: uid_for_shard,
                now,
                cg_id: req.cg_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgRemoveCollection {
                uid: uid_for_shard,
                now,
                cg_id: req.cg_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueUnlock {
                uid: uid_for_shard,
                now,
                clue_id: req.id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueRead => {
            let Some(req) = dtnext_contract::request::Anniv7thReadClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueRead {
                uid: uid_for_shard,
                now,
                clue_id: req.id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueRewards {
                uid: uid_for_shard,
                now,
                ids: req.ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewMarkAcceKnown => {
            if dtnext_contract::request::MarkStoryAcceKnownRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::StoryReviewMarkAcceKnown {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewReadStory => {
            let Some(req) = dtnext_contract::request::ReadStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewRead {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewUnlockStoryByCoin => {
            let Some(req) = dtnext_contract::request::UnlockReviewByCoinRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewUnlock {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewRewardGroup => {
            let Some(req) = dtnext_contract::request::StoryReviewRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewRewardGroup {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewTrailReward {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reward_ids: req.reward_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryFinishStory => {
            let Some(req) = dtnext_contract::request::FinishStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FinishStory {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignBreakReward {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                index_list: req.index_list.unwrap_or_default(),
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CampaignExMissionReward {
                    uid: uid_for_shard,
                    now,
                    mission_id: req.id,
                    reply,
                }
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMission {
                uid: uid_for_shard,
                now,
                mission_id: req.mission_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionList => {
            let Some(req) = dtnext_contract::request::ConfirmMissionListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMissionList {
                uid: uid_for_shard,
                now,
                mission_ids: req.mission_ids.unwrap_or_default(),
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AutoConfirmMissions {
                uid: uid_for_shard,
                now,
                mission_type: req.mission_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionGroup => {
            let Some(req) = dtnext_contract::request::ConfirmMissionGroupRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMissionGroup {
                uid: uid_for_shard,
                now,
                mission_group_id: req.mission_group_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ConfirmMultiGroupMissionList {
                    uid: uid_for_shard,
                    now,
                    mission_ids: req.mission_ids.unwrap_or_default(),
                    mission_group_ids: req.mission_group_ids.unwrap_or_default(),
                    reply,
                }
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ExchangeMissionRewards {
                uid: uid_for_shard,
                now,
                target_rewards_id: req.target_rewards_id,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroUnlockBlock {
                uid: uid_for_shard,
                now,
                retro_id: req.retro_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroTrailReward => {
            let Some(req) = dtnext_contract::request::RetroTrailRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroTrailReward {
                uid: uid_for_shard,
                now,
                retro_id: req.retro_id,
                reward_id: req.reward_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroPassReward {
                uid: uid_for_shard, now, retro_id: req.retro_id, activity_id: req.activity_id, reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
