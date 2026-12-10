use crate::bindings::PlayerResponse;
use crate::server::assist::select_strangers;
use crate::server::{send_to_shard, shard_reply, social, PostContext};
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::{json, Value};

use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act20SideCommand, Act20SideExhibitionProfile, Act20SideScope,
};

use crate::state::{AuthMode, ServerState};

const REAL_CONTESTANTS: usize = 4;
const CANDIDATE_PROBES: usize = 12;

pub(crate) async fn battle_car(ctx: PostContext<'_>, req: request::CarConfirmRequest) -> PlayerResponse {
    ctx.player().execute(Act20SideCommand::BattleCar { car: req.car }).await
}

pub(crate) async fn exhibition_car(
    ctx: PostContext<'_>,
    req: request::ExhibitionCarConfirmRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act20SideCommand::ExhibitionCar { activity_id: req.activity_id, car: req.car })
        .await
}

pub(crate) async fn judge(
    ctx: PostContext<'_>,
    req: request::CarExhibitionJudgeRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let activity_id = req.activity_id;
    let candidates = exhibition_candidates(&ctx.state, &ctx.uid, &activity_id, player.now).await;
    player.execute(Act20SideCommand::Judge { activity_id, candidates }).await
}

pub(crate) async fn pick(
    ctx: PostContext<'_>,
    req: request::CarExhibitionPickRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let out = send_to_shard(
        &ctx.state,
        &ctx.uid,
        now,
        Act20SideCommand::Pick { activity_id: req.activity_id, picked: req.picked },
    )
    .await;
    if out.as_ref().is_some_and(Result::is_ok)
        && social::social_drain(&ctx.state, &ctx.uid, now).await.is_err()
    {
        tracing::warn!(uid = %ctx.uid, "exhibition vote delivery deferred");
    }
    shard_reply(out, ctx.endpoint.status)
}

pub(crate) async fn claim_packs(
    ctx: PostContext<'_>,
    req: request::ClaimMilestoneAwardRequest,
) -> PlayerResponse {
    ctx.player().execute(Act20SideCommand::ClaimPacks { activity_id: req.activity_id }).await
}

pub(crate) async fn recycle(
    ctx: PostContext<'_>,
    req: request::RecycleExtraPartsRequest,
) -> PlayerResponse {
    ctx.player().execute(Act20SideCommand::Recycle { activity_id: req.activity_id }).await
}

pub(crate) async fn competition_start(
    ctx: PostContext<'_>,
    req: request::CarCompetitionStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act20SideCommand::CompetitionStart {
            scope: Act20SideScope::Activity(req.activity_id),
            stage_id: req.stage_id,
            car: req.car,
        })
        .await
}

pub(crate) async fn competition_finish(
    ctx: PostContext<'_>,
    req: request::CarCompetitionFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act20SideCommand::CompetitionFinish {
            scope: Act20SideScope::Activity(req.activity_id),
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
}

pub(crate) async fn retro_competition_start(
    ctx: PostContext<'_>,
    req: request::RetroCarCompetitionStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act20SideCommand::CompetitionStart {
            scope: Act20SideScope::Retro(req.retro_id),
            stage_id: req.stage_id,
            car: req.car,
        })
        .await
}

pub(crate) async fn retro_competition_finish(
    ctx: PostContext<'_>,
    req: request::RetroCarCompetitionFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act20SideCommand::CompetitionFinish {
            scope: Act20SideScope::Retro(req.retro_id),
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
}

async fn exhibition_candidates(state: &ServerState, uid: &str, id: &str, now: i64) -> Vec<Value> {
    if state.auth_mode() == AuthMode::Single || !matches!(id, "act20side" | "act20sre") {
        return Vec::new();
    }
    let mut friends = state.social().read(|social| social.friends(uid));
    let mut order = DefaultHasher::new();
    (uid, dtnext_rules::social::daily_start(now)).hash(&mut order);
    let first = order.finish() as usize;
    if !friends.is_empty() {
        let offset = first % friends.len();
        friends.rotate_left(offset);
    }
    let mut candidates = Vec::new();
    for friend in friends.iter().filter(|friend| friend.uid != uid).take(CANDIDATE_PROBES) {
        if let Some(mut candidate) = exhibition_profile(state, &friend.uid, id, now).await {
            candidate["businessCard"]["aliasName"] = json!(friend.alias);
            candidate["businessCard"]["isFriend"] = json!(true);
            candidate["businessCard"]["canRequestFriend"] = json!(false);
            candidates.push(candidate);
            if candidates.len() == REAL_CONTESTANTS {
                return candidates;
            }
        }
    }
    let Some(registered) = state.registered_social_ids() else {
        return candidates;
    };
    let excluded = friends.iter().map(|friend| friend.uid.as_str()).chain(std::iter::once(uid));
    for other in select_strangers(&registered, excluded, first, CANDIDATE_PROBES) {
        if let Some(mut candidate) = exhibition_profile(state, other, id, now).await {
            let (is_friend, can_request) = state.social().read(|social| {
                let is_friend = social.has_friend(uid, other);
                let last_request = social.last_request_ts(uid, other);
                let can_request = !is_friend
                    && !social.has_request(other, uid)
                    && (last_request == 0
                        || now.saturating_sub(last_request)
                            >= dtnext_rules::social::REQUEST_SAME_FRIEND_CD)
                    && (last_request >= dtnext_rules::social::daily_start(now)
                        || social.today_added_uids(uid, now)
                            < dtnext_rules::social::FRIEND_ADD_UID_LIMIT);
                (is_friend, can_request)
            });
            candidate["businessCard"]["aliasName"] = json!("");
            candidate["businessCard"]["isFriend"] = json!(is_friend);
            candidate["businessCard"]["canRequestFriend"] = json!(can_request);
            candidates.push(candidate);
            if candidates.len() == REAL_CONTESTANTS {
                break;
            }
        }
    }
    candidates
}

async fn exhibition_profile(state: &ServerState, uid: &str, id: &str, now: i64) -> Option<Value> {
    let result =
        send_to_shard(state, uid, now, Act20SideExhibitionProfile { activity_id: id.to_owned() })
            .await?
            .ok()?;
    let profile = dtnext_json::from_slice::<Value>(&result.bytes).ok()?;
    profile.is_object().then_some(profile)
}
