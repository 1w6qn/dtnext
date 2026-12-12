use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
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
}

pub(crate) async fn explore_event(
    ctx: PostContext<'_>,
    req: request::ExploreSelectEventOptionRequest,
) -> PlayerResponse {
    let Ok(index) = usize::try_from(req.index) else {
        return bad_request();
    };
    ctx.player()
        .execute(Command::Explore(ExploreCommand::SelectEvent { index }))
        .await
}

pub(crate) async fn explore_target(
    ctx: PostContext<'_>,
    req: request::ExploreSelectTargetOptionRequest,
) -> PlayerResponse {
    let Ok(index) = usize::try_from(req.index) else {
        return bad_request();
    };
    ctx.player()
        .execute(Command::Explore(ExploreCommand::SelectTarget { index }))
        .await
}

crate::bindings::player_commands! {
    explore_pass(_: request::ExploreConfirmPassTargetRequest) =>
        Command::Explore(ExploreCommand::ConfirmPassTarget);
    explore_settle(_: request::ExploreSettleGameRequest) => Command::Explore(ExploreCommand::Settle);
    explore_give_up(_: request::ExploreGiveUpGameRequest) => Command::Explore(ExploreCommand::GiveUp);
}
