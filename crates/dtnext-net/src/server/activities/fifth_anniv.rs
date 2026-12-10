use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_rules::fifth_anniv::{ArchiveClaim, Command, ExploreCommand};

pub(crate) async fn archive_enter(
    ctx: PostContext<'_>,
    req: request::MissionArchiveClaimEntryRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Archive {
            topic_id: req.topic_id,
            claim: ArchiveClaim::Entry,
        })
        .await
}

pub(crate) async fn archive_claim(
    ctx: PostContext<'_>,
    req: request::MissionArchiveClaimNodeRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Archive {
            topic_id: req.topic_id,
            claim: ArchiveClaim::Node(req.node_id),
        })
        .await
}

pub(crate) async fn explore_single(
    ctx: PostContext<'_>,
    req: request::ExploreClaimSingleMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::ClaimMission(req.id)))
        .await
}

pub(crate) async fn explore_all(
    ctx: PostContext<'_>,
    req: request::ExploreClaimAllMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::ClaimMissions(req.id_list)))
        .await
}

pub(crate) async fn explore_init(
    ctx: PostContext<'_>,
    req: request::ExploreSelectInitGroupRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::SelectGroup {
            group_id: req.group_id,
            heritage: req.heritage,
        }))
        .await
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

pub(crate) async fn explore_pass(
    ctx: PostContext<'_>,
    _: request::ExploreConfirmPassTargetRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::ConfirmPassTarget))
        .await
}

pub(crate) async fn explore_settle(
    ctx: PostContext<'_>,
    _: request::ExploreSettleGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::Settle))
        .await
}

pub(crate) async fn explore_give_up(
    ctx: PostContext<'_>,
    _: request::ExploreGiveUpGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Command::Explore(ExploreCommand::GiveUp))
        .await
}
