//! 两种助战查询共用真实提供者、关系快照及原生名片投影。

use super::{
    ServerState, ShardRequest, bad_request, json_ok, send_to_shard, service_unavailable,
    shard_reply,
};
use bytes::Bytes;
use http::Response;
use http_body_util::Full;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

type Reply = Response<Full<Bytes>>;

#[derive(Default)]
pub(crate) struct AssistRefresh(Mutex<BTreeMap<String, RefreshEntry>>);

#[derive(Default)]
struct RefreshEntry {
    rotation: usize,
    last_used: i64,
    last_refresh: Option<i64>,
    consecutive: u32,
    allow_ask: i64,
    last_battle: Option<String>,
}

impl AssistRefresh {
    fn view(&self, uid: &str, now: i64, ask: bool, battle: Option<String>) -> (usize, i64) {
        let mut cache = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !cache.contains_key(uid) && cache.len() >= 8192 {
            cache.retain(|_, entry| now.saturating_sub(entry.last_used) < 600);
            if cache.len() >= 8192 {
                if let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_used)
                    .map(|(uid, _)| uid.clone())
                {
                    cache.remove(&oldest);
                }
            }
        }
        let entry = cache
            .entry(uid.to_string())
            .or_insert_with(|| RefreshEntry {
                last_battle: battle.clone(),
                ..Default::default()
            });
        entry.last_used = now;
        if entry.last_battle != battle {
            entry.rotation = entry.rotation.wrapping_add(1);
            entry.last_battle = battle;
        }
        if ask && now >= entry.allow_ask {
            if entry
                .last_refresh
                .is_none_or(|last| now.saturating_sub(last) >= 600)
            {
                entry.consecutive = 0;
            }
            // 官方未公布具体阶梯；采用短冷却、连续刷新递增、十分钟重置。
            let cooldown = (3_i64 << entry.consecutive.min(5)).min(60);
            entry.consecutive = entry.consecutive.saturating_add(1);
            entry.last_refresh = Some(now);
            entry.allow_ask = now.saturating_add(cooldown);
            entry.rotation = entry.rotation.wrapping_add(1);
        }
        (entry.rotation, entry.allow_ask.max(now))
    }
}

pub(super) fn playable_profession(profession: &str) -> bool {
    matches!(
        profession,
        "PIONEER" | "WARRIOR" | "TANK" | "SNIPER" | "CASTER" | "MEDIC" | "SUPPORT" | "SPECIAL"
    )
}

pub(super) async fn quest_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    profession: &str,
    squad_id: Option<String>,
    ask_refresh: bool,
) -> Result<Reply, std::convert::Infallible> {
    if !playable_profession(profession) {
        return Ok(bad_request());
    }
    let (excluded, last_battle): (BTreeSet<String>, Option<String>) =
        match send_to_shard(state, uid, |reply| ShardRequest::QuestAssistContext {
            uid: uid.to_string(),
            squad_id,
            reply,
        })
        .await
        {
            Some(Ok(out)) => match serde_json::from_slice(&out.bytes) {
                Ok(context) => context,
                Err(_) => return Ok(service_unavailable()),
            },
            out => return Ok(shard_reply(out, 200)),
        };
    let (rotation, allow_ask) = state
        .assist_refresh
        .view(uid, now, ask_refresh, last_battle);
    let profiles = match providers(state, uid, rotation).await {
        Ok(profiles) => profiles,
        Err(out) => return Ok(out),
    };
    let ids: Vec<String> = profiles
        .iter()
        .flat_map(|profile| slots(profile).map(|(_, id)| id))
        .filter(|id| !excluded.contains(*id))
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (professions, limit): (Vec<Option<String>>, usize) = if ids.is_empty() {
        (Vec::new(), 0)
    } else {
        match send_to_shard(state, uid, |reply| ShardRequest::QuestCharProfessions {
            char_ids: ids.clone(),
            reply,
        })
        .await
        {
            Some(Ok(out)) => match serde_json::from_slice(&out.bytes) {
                Ok(values) => values,
                Err(_) => return Ok(service_unavailable()),
            },
            out => return Ok(shard_reply(out, 200)),
        }
    };
    let allowed: BTreeSet<_> = ids
        .iter()
        .zip(professions.iter())
        .filter_map(|(id, actual)| (actual.as_deref() == Some(profession)).then_some(id.as_str()))
        .collect();
    let mut used = BTreeSet::new();
    let (mut normal, mut stars) = (Vec::new(), Vec::new());
    for mut profile in profiles {
        let starred = profile["isStarFriend"].as_bool() == Some(true);
        let list = if starred { &mut stars } else { &mut normal };
        if list.len() >= limit {
            continue;
        }
        let chosen = slots(&profile)
            .find(|(_, id)| allowed.contains(id) && !used.contains(*id))
            .map(|(index, id)| (index, id.to_string()));
        if let Some((index, id)) = chosen {
            used.insert(id);
            profile["assistSlotIndex"] = json!(index);
            list.push(profile);
        }
    }
    Ok(json_ok(
        dtnext_contract::response::quest_get_assist_list_body(
            &allow_ask.to_string().into_bytes(),
            &serde_json::to_vec(&normal).expect("JSON assist list"),
            &serde_json::to_vec(&stars).expect("JSON star assist list"),
        ),
    ))
}

fn slots(profile: &Value) -> impl Iterator<Item = (usize, &str)> {
    profile["assistCharList"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, slot)| Some((index, slot["charId"].as_str()?)))
}

struct Provider {
    uid: String,
    alias: Option<String>,
    friend: bool,
    starred: bool,
    pending: bool,
}

pub(super) async fn providers(
    state: &ServerState,
    uid: &str,
    rotation: usize,
) -> Result<Vec<Value>, Reply> {
    let registered = super::social_routes::social_player_ids(state).await?;
    let candidates = state.social().read(|social| {
        let friends = social.friends(uid);
        let ids: BTreeSet<_> = friends.iter().map(|friend| friend.uid.as_str()).collect();
        let strangers: Vec<_> = registered
            .iter()
            .filter(|other| other.as_str() != uid && !ids.contains(other.as_str()))
            .collect();
        // 查遍好友；陌生人滚动抽样，避免为一次查询冷启整个账号库。
        let mut candidates: Vec<_> = strangers
            .iter()
            .cycle()
            .skip(rotation % strangers.len().max(1))
            .take(strangers.len().min(64))
            .map(|other| Provider {
                uid: (*other).to_string(),
                alias: None,
                friend: false,
                starred: false,
                pending: social.has_request(other, uid) || social.has_request(uid, other),
            })
            .collect();
        let mut friends: Vec<_> = friends
            .into_iter()
            .filter(|friend| friend.uid != uid)
            .map(|friend| Provider {
                uid: friend.uid,
                alias: (!friend.alias.is_empty()).then_some(friend.alias),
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
        friends.append(&mut candidates);
        friends
    });
    let mut profiles = Vec::new();
    // 每批并行、按原顺序收集，既不串行等待所有分片，也不填满单个分片邮箱。
    for batch in candidates.chunks(16) {
        let calls = batch
            .iter()
            .map(|candidate| {
                let (reply, rx) = tokio::sync::oneshot::channel();
                let request = ShardRequest::SocialProfile {
                    uid: candidate.uid.clone(),
                    require_existing: true,
                    context: None,
                    sort_keys: Vec::new(),
                    reply,
                };
                state
                    .handle_for(&candidate.uid)
                    .send(request)
                    .ok()
                    .map(|_| rx)
            })
            .collect::<Vec<_>>();
        for (candidate, call) in batch.iter().zip(calls) {
            let out = match call {
                Some(rx) => rx.await.ok(),
                None => None,
            };
            let out = match out {
                Some(Ok(out)) => out,
                Some(Err(err)) if err.status == 400 => continue,
                out => return Err(shard_reply(out, 200)),
            };
            let profile: Value =
                serde_json::from_slice(&out.bytes).map_err(|_| service_unavailable())?;
            if slots(&profile).next().is_none() {
                continue;
            }
            profiles.push(json!({
                "uid": candidate.uid,
                "nickName": profile["nickName"],
                "nickNumber": profile["nickNumber"],
                "serverName": profile["serverName"],
                "level": profile["level"],
                "avatar": profile["avatar"],
                "secretary": profile["secretary"],
                "secretarySkinId": profile["secretarySkinId"],
                "secretarySkinSp": profile["secretarySkinSp"],
                "lastOnlineTime": profile["lastOnlineTime"],
                "recentVisited": profile["recentVisited"],
                "aliasName": candidate.alias,
                "isFriend": candidate.friend,
                "isStarFriend": candidate.starred,
                "canRequestFriend": !candidate.friend && !candidate.pending
                    && profile["friendPrivate"].as_bool() != Some(true),
                "assistCharList": profile["assistCharList"],
            }));
        }
    }
    Ok(profiles)
}
