//! 两种助战查询共用真实提供者、关系快照及原生名片投影。

use dtnext_shard::player_ops::rlv2::Rlv2Command;
use dtnext_shard::player_ops;

use super::{
    ServerState, bad_request, json_ok, send_to_shard, service_unavailable,
    shard_reply,
};
use bytes::Bytes;
use http::Response;
use http_body_util::Full;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

type Reply = Response<Full<Bytes>>;

#[derive(Default)]
pub(crate) struct AssistRefresh(Mutex<BTreeMap<String, CachedRefresh>>);

#[derive(Default)]
struct CachedRefresh {
    last_used: i64,
    entry: Arc<AsyncMutex<RefreshEntry>>,
}

#[derive(Clone, Default)]
struct RefreshEntry {
    rotation: usize,
    ticket_rotations: [usize; PLAYABLE_PROFESSIONS.len()],
    last_refresh: Option<i64>,
    consecutive: u32,
    allow_ask: i64,
    last_battle: Option<String>,
    quest_seen: bool,
}

impl AssistRefresh {
    fn entry(&self, uid: &str, now: i64) -> Arc<AsyncMutex<RefreshEntry>> {
        let mut cache = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !cache.contains_key(uid) && cache.len() >= 8192 {
            cache.retain(|_, cached| Arc::strong_count(&cached.entry) > 1
                || now.saturating_sub(cached.last_used) < 600);
            if cache.len() >= 8192 {
                if let Some(oldest) = cache
                    .iter()
                    .filter(|(_, cached)| Arc::strong_count(&cached.entry) == 1)
                    .min_by_key(|(_, entry)| entry.last_used)
                    .map(|(uid, _)| uid.clone())
                {
                    cache.remove(&oldest);
                }
            }
        }
        let cached = cache.entry(uid.to_string()).or_default();
        cached.last_used = now;
        Arc::clone(&cached.entry)
    }

}

impl RefreshEntry {
    fn view(&mut self, now: i64, ask: bool, battle: Option<String>) -> (usize, i64) {
        if !self.quest_seen {
            self.quest_seen = true;
            self.last_battle = battle.clone();
        }
        if self.last_battle != battle {
            self.rotation = self.rotation.wrapping_add(1);
            self.last_battle = battle;
        }
        if ask && now >= self.allow_ask {
            if self.last_refresh.is_none_or(|last| now.saturating_sub(last) >= 600) {
                self.consecutive = 0;
            }
            // 官方未公布具体阶梯；采用短冷却、连续刷新递增、十分钟重置。
            let cooldown = (3_i64 << self.consecutive.min(5)).min(60);
            self.consecutive = self.consecutive.saturating_add(1);
            self.last_refresh = Some(now);
            self.allow_ask = now.saturating_add(cooldown);
            self.rotation = self.rotation.wrapping_add(1);
        }
        (self.rotation, self.allow_ask.max(now))
    }
}

const PLAYABLE_PROFESSIONS: [&str; 8] = [
    "PIONEER", "WARRIOR", "TANK", "SNIPER", "CASTER", "MEDIC", "SUPPORT", "SPECIAL",
];

pub(super) async fn ticket_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    status: u16,
    ticket_index: String,
    profession: String,
) -> Reply {
    let Some(index) = PLAYABLE_PROFESSIONS.iter().position(|name| *name == profession) else {
        return bad_request();
    };
    let mut entry = state.assist_refresh.entry(uid, now).lock_owned().await;
    let page = entry.ticket_rotations[index];
    let assist_list = match providers(state, uid, now, page, true).await {
        Ok(profiles) => profiles,
        Err(reply) => return reply,
    };
    let command = Rlv2Command::GetTicketAssistList { ticket_index, profession, assist_list };
    let out = send_to_shard(state, uid, now, command).await;
    if matches!(out, Some(Ok(_))) {
        entry.ticket_rotations[index] = page.wrapping_add(1);
    }
    shard_reply(out, status)
}

pub(super) async fn quest_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    profession: &str,
    squad_id: Option<String>,
    ask_refresh: bool,
) -> Reply {
    if !PLAYABLE_PROFESSIONS.contains(&profession) {
        return bad_request();
    }
    let mut entry = state.assist_refresh.entry(uid, now).lock_owned().await;
    let (excluded, last_battle): (BTreeSet<String>, Option<String>) =
        match send_to_shard(state, uid, now, player_ops::battle::QuestAssistContext { squad_id })
        .await
        {
            Some(Ok(out)) => match dtnext_json::from_slice(&out.bytes) {
                Ok(context) => context,
                Err(_) => return service_unavailable(),
            },
            out => return shard_reply(out, 200),
        };
    let mut candidate = entry.clone();
    let (rotation, allow_ask) = candidate.view(now, ask_refresh, last_battle);
    let profiles = match providers(state, uid, now, rotation, false).await {
        Ok(profiles) => profiles,
        Err(out) => return out,
    };
    let ids: Vec<String> = profiles
        .iter()
        .flat_map(slots)
        .filter(|(_, base, _)| !excluded.contains(*base))
        .map(|(_, _, form)| form.to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (professions, limit): (Vec<Option<String>>, usize) = if ids.is_empty() {
        (Vec::new(), 0)
    } else {
        match send_to_shard(state, uid, now, player_ops::battle::QuestCharProfessions { char_ids: ids.clone() })
        .await
        {
            Some(Ok(out)) => match dtnext_json::from_slice(&out.bytes) {
                Ok(values) => values,
                Err(_) => return service_unavailable(),
            },
            out => return shard_reply(out, 200),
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
            .find(|(_, base, form)| {
                !excluded.contains(*base) && !used.contains(*base) && allowed.contains(*form)
            })
            .map(|(index, base, _)| (index, base.to_owned()));
        if let Some((index, id)) = chosen {
            used.insert(id);
            profile["assistSlotIndex"] = json!(index);
            list.push(profile);
        }
    }
    if normal.is_empty() && stars.is_empty() {
        if let Some(catalog) = state.local_quest_assists(uid) {
            if let Some(offers) = catalog.professions.get(profession) {
                let available: Vec<_> = offers.iter()
                    .filter(|offer| slots(offer).next().is_some_and(|(_, base, _)| !excluded.contains(base)))
                    .collect();
                if !available.is_empty() {
                    normal.extend(available.iter().cycle().skip(rotation % available.len())
                        .take(available.len().min(catalog.display_limit))
                        .map(|&profile| profile.clone()));
                }
            }
        }
    }
    let response = json_ok(
        dtnext_contract::response::quest_get_assist_list_body(
            &allow_ask.to_string().into_bytes(),
            &serde_json::to_vec(&normal).expect("JSON assist list"),
            &serde_json::to_vec(&stars).expect("JSON star assist list"),
        ),
    );
    *entry = candidate;
    response
}

fn slots(profile: &Value) -> impl Iterator<Item = (usize, &str, &str)> {
    profile["assistCharList"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, slot)| {
            let base = slot["charId"].as_str()?;
            let form = slot["currentTmpl"].as_str().filter(|id| !id.is_empty()).unwrap_or(base);
            Some((index, base, form))
        })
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
) -> Result<Vec<Value>, Reply> {
    let registered = state.registered_social_ids().ok_or_else(service_unavailable)?;
    let candidates = state.social().read(|social| {
        let friends = social.friends(uid);
        let excluded = friends.iter().map(|friend| friend.uid.as_str())
            .chain(std::iter::once(uid));
        let offset = if ticket { rotation.wrapping_mul(64) } else { rotation };
        let mut candidates: Vec<_> = select_strangers(&registered, excluded, offset, 64)
            .map(|other| {
                Provider {
                    uid: other.clone(),
                    alias: None,
                    friend: false,
                    starred: false,
                    pending: social.has_request(other, uid) || social.has_request(uid, other),
                }
            }).collect();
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
        let calls = batch.iter().map(|candidate| {
            send_to_shard(state, &candidate.uid, now, player_ops::social::SocialProfile {
                context: None,
                sort_keys: Vec::new(),
                nickname: None,
            })
        });
        for (candidate, out) in batch.iter().zip(futures_util::future::join_all(calls).await) {
            let out = match out {
                Some(Ok(out)) => out,
                Some(Err(err)) if err.status == 400 => continue,
                out => return Err(shard_reply(out, 200)),
            };
            let profile: Value =
                dtnext_json::from_slice(&out.bytes).map_err(|_| service_unavailable())?;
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
