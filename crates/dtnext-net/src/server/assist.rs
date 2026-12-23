//! 两种助战查询共用真实提供者、关系快照及原生名片投影。

use dtnext_rules::social::{assist_slots, ASSIST_PROFESSIONS};
use dtnext_shard::{player_ops, PlayerOperation};
use crate::bindings::PlayerResponse;
use super::{ServerState, bad_request, send_to_shard, service_unavailable, shard_reply};
use serde_json::{Value, json};
use std::sync::Arc;

async fn dispatch<C: PlayerOperation>(
    state: &ServerState, uid: &str, now: i64, command: C,
) -> Result<C::Output, PlayerResponse> {
    match send_to_shard(state, uid, now, command).await {
        Some(Ok(value)) => Ok(value),
        Some(Err(err)) => Err(shard_reply(Some(Err(err)), 200)),
        None => Err(service_unavailable()),
    }
}

pub(super) async fn ticket_list(
    state: &ServerState, uid: &str, now: i64, status: u16, ticket_index: String, profession: String,
) -> PlayerResponse {
    if !ASSIST_PROFESSIONS.contains(&profession.as_str()) { return bad_request(); }
    loop {
        let page = match dispatch(state, uid, now, player_ops::rlv2::TicketAssistPage { profession: profession.clone() }).await {
            Ok(page) => page, Err(reply) => return reply,
        };
        let assist_list = match providers(state, uid, now, page as usize, true).await {
            Ok(profiles) => profiles, Err(reply) => return reply,
        };
        let command = player_ops::rlv2::GetTicketAssistList {
            ticket_index: ticket_index.clone(), profession: profession.clone(), page, assist_list,
        };
        match dispatch(state, uid, now, command).await {
            Ok(Some(reply)) => return shard_reply(Some(Ok(reply)), status),
            Ok(None) => continue, // Another request consumed this exact profession page first.
            Err(reply) => return reply,
        }
    }
}

pub(super) async fn quest_list(
    state: &ServerState, uid: &str, now: i64, profession: &str, squad_id: Option<String>, ask_refresh: bool,
) -> PlayerResponse {
    if !ASSIST_PROFESSIONS.contains(&profession) { return bad_request(); }
    loop {
        let plan = match dispatch(state, uid, now, player_ops::battle::QuestAssistPlan {
            squad_id: squad_id.clone(), ask: ask_refresh,
        }).await {
            Ok(plan) => plan, Err(reply) => return reply,
        };
        let profiles = match providers(state, uid, now, plan.rotation, false).await {
            Ok(profiles) => profiles, Err(reply) => return reply,
        };
        let local = state.local_quest_assists(uid)
            .map(|catalog| plan.local_offers(catalog, profession)).unwrap_or_default();
        let command = player_ops::battle::FinishQuestAssist {
            profession: profession.to_owned(), expected: plan, profiles, local,
        };
        match dispatch(state, uid, now, command).await {
            Ok(Some(reply)) => return shard_reply(Some(Ok(reply)), 200),
            Ok(None) => continue, // Roster, battle or squad changed while fetching providers.
            Err(reply) => return reply,
        }
    }
}

struct Provider {
    uid: String,
    alias: Option<String>,
    friend: bool,
    starred: bool,
    pending: bool,
}

/// excluded 是目录内已排序、去重的好友与自身位置。
pub(super) fn select_strangers<'a, I>(
    registered: &'a [String], excluded: I, offset: usize, limit: usize,
) -> impl Iterator<Item = &'a String> + 'a
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let mut indices: Vec<_> = excluded.into_iter()
        .filter_map(|uid| registered.binary_search_by(|other| other.as_str().cmp(uid.as_ref())).ok())
        .collect();
    indices.sort_unstable();
    indices.dedup();
    stranger_indices(registered.len(), &indices, offset, limit)
        .into_iter().map(|index| &registered[index])
}

fn stranger_indices(registered: usize, excluded: &[usize], offset: usize, limit: usize) -> Vec<usize> {
    let total = registered - excluded.len();
    let mut selected = Vec::with_capacity(total.min(limit));
    if total == 0 {
        return selected;
    }
    // 非好友序号映射回目录，不复制/过滤全服 UID。
    let mut index = offset % total;
    for &skip in excluded {
        if skip > index { break; }
        index += 1;
    }
    for _ in 0..total.min(limit) {
        selected.push(index);
        index = (index + 1) % registered;
        while excluded.binary_search(&index).is_ok() {
            index = (index + 1) % registered;
        }
    }
    selected
}
async fn providers(
    state: &ServerState,
    uid: &str,
    now: i64,
    rotation: usize,
    ticket: bool,
) -> Result<Vec<Value>, PlayerResponse> {
    let registered = state.router.registered_social_ids().ok_or_else(service_unavailable)?;
    let candidates = state.social.read(|social| {
        let friends = social.friends(uid);
        let excluded = friends.iter().map(|friend| friend.uid.as_str())
            .chain(std::iter::once(uid));
        let offset = if ticket { rotation.wrapping_mul(64) } else { rotation };
        let candidates = select_strangers(&registered, excluded, offset, 64)
            .map(|other| {
                Provider {
                    uid: other.clone(),
                    alias: None,
                    friend: false,
                    starred: false,
                    pending: social.has_request(other, uid) || social.has_request(uid, other),
                }
            });
        let mut friends: Vec<_> = friends
            .iter()
            .filter(|friend| friend.uid != uid)
            .map(|friend| Provider {
                uid: friend.uid.clone(),
                alias: (!friend.alias.is_empty()).then(|| friend.alias.clone()),
                friend: true,
                starred: friend.star,
                pending: false,
            })
            .collect();
        friends.sort_by_key(|friend| !friend.starred);
        let first_normal = friends.partition_point(|friend| friend.starred);
        let ordinary = &mut friends[first_normal..];
        let len = ordinary.len().max(1);
        ordinary.rotate_left(rotation % len);
        friends.extend(candidates);
        friends
    });
    let mut profiles = Vec::new();
    // 每批并行、按原顺序收集，既不串行等待所有分片，也不填满单个分片邮箱。
    for batch in candidates.chunks(16) {
        let calls = batch.iter().map(|candidate| {
            send_to_shard(state, &candidate.uid, now, player_ops::social::SocialProfile {
                context: None,
                sort_keys: Arc::default(),
                nickname: None,
            })
        });
        for (candidate, out) in batch.iter().zip(futures_util::future::join_all(calls).await) {
            let out = match out {
                Some(Ok(out)) => out,
                Some(Err(err)) if err.status == 400 => continue,
                out => return Err(shard_reply(out, 200)),
            };
            let mut profile: Value =
                dtnext_json::from_slice(&out.bytes).map_err(|_| service_unavailable())?;
            if assist_slots(&profile).next().is_none() {
                continue;
            }
            let mut offer = json!({
                "uid": candidate.uid,
                "aliasName": candidate.alias,
                "isFriend": candidate.friend,
                "isStarFriend": candidate.starred,
                "canRequestFriend": !candidate.friend && !candidate.pending
                    && profile["friendPrivate"].as_bool() != Some(true),
            });
            for key in [
                "nickName", "nickNumber", "serverName", "level", "avatar", "secretary",
                "secretarySkinId", "secretarySkinSp", "lastOnlineTime", "recentVisited",
                "assistCharList",
            ] {
                offer[key] = profile[key].take();
            }
            profiles.push(offer);
        }
    }
    Ok(profiles)
}
