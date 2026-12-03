use std::collections::BTreeSet;
use std::convert::Infallible;
use std::hash::{DefaultHasher, Hash, Hasher};

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;
use serde_json::{json, Value};

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act20SideCommand, Act20SideScope, ShardRequest};

use super::{bad_request, send_to_shard, shard_reply, social_routes};
use crate::state::{AuthMode, ServerState};

const REAL_CONTESTANTS: usize = 4;
const CANDIDATE_PROBES: usize = 12;

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let now = clock.server_time_seconds();
    let command = match handler {
        Handler::Act20sideBattleCar => Act20SideCommand::BattleCar {
            car: parse!(CarConfirmRequest).car,
        },
        Handler::Act20sideExhibitionCar => {
            let req = parse!(ExhibitionCarConfirmRequest);
            Act20SideCommand::ExhibitionCar {
                activity_id: req.activity_id,
                car: req.car,
            }
        }
        Handler::Act20sideJudge => {
            let activity_id = parse!(CarExhibitionJudgeRequest).activity_id;
            let candidates = exhibition_candidates(state, uid, &activity_id, now).await;
            Act20SideCommand::Judge {
                activity_id,
                candidates,
            }
        }
        Handler::Act20sidePick => {
            let req = parse!(CarExhibitionPickRequest);
            Act20SideCommand::Pick {
                activity_id: req.activity_id,
                picked: req.picked,
            }
        }
        Handler::Act20sideClaimPacks => Act20SideCommand::ClaimPacks {
            activity_id: parse!(ClaimMilestoneAwardRequest).activity_id,
        },
        Handler::Act20sideRecycle => Act20SideCommand::Recycle {
            activity_id: parse!(RecycleExtraPartsRequest).activity_id,
        },
        Handler::Act20sideCompetitionStart => {
            let req = parse!(CarCompetitionStartRequest);
            Act20SideCommand::CompetitionStart {
                scope: Act20SideScope::Activity(req.activity_id),
                stage_id: req.stage_id,
                car: req.car,
            }
        }
        Handler::Act20sideCompetitionFinish => {
            let req = parse!(CarCompetitionFinishRequest);
            Act20SideCommand::CompetitionFinish {
                scope: Act20SideScope::Activity(req.activity_id),
                data: req.data,
                battle_data: req.battle_data,
            }
        }
        Handler::Act20sideRetroCompetitionStart => {
            let req = parse!(RetroCarCompetitionStartRequest);
            Act20SideCommand::CompetitionStart {
                scope: Act20SideScope::Retro(req.retro_id),
                stage_id: req.stage_id,
                car: req.car,
            }
        }
        Handler::Act20sideRetroCompetitionFinish => {
            let req = parse!(RetroCarCompetitionFinishRequest);
            Act20SideCommand::CompetitionFinish {
                scope: Act20SideScope::Retro(req.retro_id),
                data: req.data,
                battle_data: req.battle_data,
            }
        }
        _ => unreachable!("non-act20side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act20Side {
        uid: uid.to_owned(),
        now,
        command,
        reply,
    })
    .await;
    if handler == Handler::Act20sidePick
        && out.as_ref().is_some_and(Result::is_ok)
        && social_routes::social_drain(state, uid, now).await.is_err()
    {
        tracing::warn!(uid, "exhibition vote delivery deferred");
    }
    Ok(shard_reply(out, status))
}

async fn exhibition_candidates(state: &ServerState, uid: &str, id: &str, now: i64) -> Vec<Value> {
    if state.auth_mode() == AuthMode::Single || !matches!(id, "act20side" | "act20sre") {
        return Vec::new();
    }
    let mut friends = state.social().read(|social| social.friends(uid));
    let mut excluded: BTreeSet<_> = friends.iter().map(|friend| friend.uid.clone()).collect();
    excluded.insert(uid.to_owned());
    let mut order = DefaultHasher::new();
    (uid, dtnext_rules::social::daily_start(now)).hash(&mut order);
    let first = order.finish() as usize;
    if !friends.is_empty() {
        let offset = first % friends.len();
        friends.rotate_left(offset);
    }
    let mut candidates = Vec::new();
    for friend in friends
        .iter()
        .filter(|friend| friend.uid != uid)
        .take(CANDIDATE_PROBES)
    {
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
    let Ok(mut public) = social_routes::social_player_ids(state).await else {
        return candidates;
    };
    public.retain(|other| !excluded.contains(other));
    if !public.is_empty() {
        let offset = first % public.len();
        public.rotate_left(offset);
    }
    for other in public.iter().take(CANDIDATE_PROBES) {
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
                        || social.today_added_uids(uid, now) < dtnext_rules::social::FRIEND_ADD_UID_LIMIT);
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
    let result = send_to_shard(state, uid, |reply| {
        ShardRequest::Act20SideExhibitionProfile {
            uid: uid.to_owned(),
            activity_id: id.to_owned(),
            now,
            reply,
        }
    })
    .await?
    .ok()?;
    let profile = serde_json::from_slice::<Value>(&result.bytes).ok()?;
    profile.is_object().then_some(profile)
}
