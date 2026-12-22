pub(super) mod firework_workshop {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::FireworkWorkshopCommand;

    crate::bindings::player_commands! {
        firework_change_animal(request: request::FireworkChangeAnimalRequest) =>
            FireworkWorkshopCommand::ChangeAnimal(request.animal);
        firework_save_plate_slots(request: request::FireworkSavePlateSlotRequest) prepare {
            let Ok(slots) = serde_json::from_value(request.slots) else {
                return bad_request();
            };
        } => FireworkWorkshopCommand::SaveSlots(slots);
    }
}

pub(super) mod act_dp {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::ActDpCommand;

    crate::bindings::player_commands! {
        battle_start(req: request::ActVasebreakerBattleStartRequest, execute_with_assist(assist_friend)) =>
            ActDpCommand::Start {
                stage_id: req.stage_id,
                squad: req.squad,
                assist_friend,
            };
        battle_finish(req: request::ActVasebreakerBattleFinishRequest) prepare {
            if !req.battle_data.is_object()
                || !(req.one_click_activation.is_null() || req.one_click_activation.is_object())
                || !(req.trap_status.is_null() || req.trap_status.is_array())
            {
                return bad_request();
            }
        } => ActDpCommand::Finish {
            data: req.data,
            battle_data: req.battle_data,
            one_click_activation: req.one_click_activation,
            trap_status: req.trap_status,
        };
    }
}

pub(super) mod arkodc {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::arkodc::ArkOdcCommand;

    crate::bindings::player_commands! {
        ark_odc_battle_start(request::ArkOdcBattleStartRequest =>
            ArkOdcCommand::BattleStart { group_id, topic_id, stage_id });
        ark_odc_battle_finish(req: request::ArkOdcBattleFinishRequest) prepare {
            if !req.battle_data.is_object() {
                return bad_request();
            }
        } => ArkOdcCommand::BattleFinish {
            data: req.data,
            battle_data: req.battle_data,
            operation_id: req.operation_id.unwrap_or_default(),
            actor_id: req.actor_id.unwrap_or_default(),
        };
        ark_odc_save_position(req: request::ArkOdcTaskSavePositionRequest) prepare {
            let (Some(x), Some(y), Some(z)) = (req.x.as_f64(), req.y.as_f64(), req.z.as_f64()) else {
                return bad_request();
            };
        } => ArkOdcCommand::SavePosition { group_id: req.group_id, topic_id: req.topic_id, x, y, z };
        ark_odc_trigger_interaction(req: request::ArkOdcTriggerActionRequest) =>
            ArkOdcCommand::TriggerInteraction {
                group_id: req.group_id,
                topic_id: req.topic_id,
                operation_id: req.operation_id.unwrap_or_default(),
                actor_id: req.actor_id.unwrap_or_default(),
                avg_id: req.avg_id.filter(|id| !id.is_empty()),
                award_id: req.award_id.filter(|id| !id.is_empty()),
            };
        ark_odc_restart(request::ArkOdcTaskRestartRequest => ArkOdcCommand::Restart { group_id, topic_id });
    }
}

pub(super) mod fifth_anniv {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_contract::request;
    use dtnext_rules::fifth_anniv::{ArchiveClaim, Command, ExploreCommand};

    crate::bindings::player_commands! {
        archive_enter(req: request::MissionArchiveClaimEntryRewardRequest) => Command::Archive {
            topic_id: req.topic_id,
            claim: ArchiveClaim::Entry,
        };
        archive_claim(req: request::MissionArchiveClaimNodeRewardRequest) => Command::Archive {
            topic_id: req.topic_id,
            claim: ArchiveClaim::Node(req.node_id),
        };
        explore_single(req: request::ExploreClaimSingleMissionRequest) =>
            Command::Explore(ExploreCommand::ClaimMission(req.id));
        explore_all(req: request::ExploreClaimAllMissionRequest) =>
            Command::Explore(ExploreCommand::ClaimMissions(req.id_list));
        explore_init(req: request::ExploreSelectInitGroupRequest) =>
            Command::Explore(ExploreCommand::SelectGroup {
                group_id: req.group_id,
                heritage: req.heritage,
            });
        explore_event(req: request::ExploreSelectEventOptionRequest) =>
            Command::Explore(ExploreCommand::SelectEvent { index: req.index as usize });
        explore_target(req: request::ExploreSelectTargetOptionRequest) =>
            Command::Explore(ExploreCommand::SelectTarget { index: req.index as usize });
        explore_pass(_: request::ExploreConfirmPassTargetRequest) =>
            Command::Explore(ExploreCommand::ConfirmPassTarget);
        explore_settle(_: request::ExploreSettleGameRequest) => Command::Explore(ExploreCommand::Settle);
        explore_give_up(_: request::ExploreGiveUpGameRequest) => Command::Explore(ExploreCommand::GiveUp);
    }
}

pub(super) mod story_collection_legacy {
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
}
