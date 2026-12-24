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
