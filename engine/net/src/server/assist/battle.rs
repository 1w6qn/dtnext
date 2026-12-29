use dtnext_shard::player_ops::battle::NativeQuestAssist;
use crate::server::*;

pub(in crate::server) struct BattleAssist {
    pub(in crate::server) assist_friend: Option<String>,
    pub(in crate::server) provider_uid: Option<String>,
    pub(in crate::server) provider_is_friend: bool,
    pub(in crate::server) native_assist: Option<NativeQuestAssist>,
}

struct NativeAssistIdentity<'a> {
    uid: &'a str,
    slot: usize,
    char_id: &'a str,
    template: &'a str,
}

async fn resolve_legacy_battle_assist(
    state: &ServerState,
    uid: &str,
    now: i64,
    friend: &serde_json::Value,
) -> Result<BattleAssist, PlayerResponse> {
    let provider_uid = battle_provider_uid(friend);
    if let Some(provider) = provider_uid.as_ref() {
        if provider == uid {
            return Err(bad_request());
        }
        social::social_profile(state, now, provider).await?;
    }
    let provider_is_friend = provider_uid
        .as_ref()
        .is_some_and(|provider| state.social.read(|social| social.has_friend(uid, provider)));
    Ok(BattleAssist {
        assist_friend: start_battle_assist(friend),
        provider_uid,
        provider_is_friend,
        native_assist: None,
    })
}

fn battle_provider_uid(friend: &serde_json::Value) -> Option<String> {
    ["uid", "friendId"]
        .into_iter()
        .filter_map(|key| friend.get(key))
        .find_map(|value| {
            value
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .or_else(|| value.as_u64().map(|id| id.to_string()))
        })
}

pub(in crate::server) async fn resolve_battle_assist(
    state: &ServerState,
    uid: &str,
    now: i64,
    friend: &serde_json::Value,
) -> Result<BattleAssist, PlayerResponse> {
    if friend.get("assistSlotIndex").is_none() && friend.get("assistChar").is_none() {
        return resolve_legacy_battle_assist(state, uid, now, friend).await;
    }
    use sha2::{Digest, Sha256};

    let identity = parse_native_assist(uid, friend)?;
    let local = identity.uid.starts_with(dtnext_rules::social::LOCAL_QUEST_ASSIST_PREFIX);
    let offered = if local {
        load_local_quest_assist(state, uid, &identity)
    } else {
        load_assist_snapshot(state, now, &identity).await
    };
    let build = match offered {
        Ok(offered) => dtnext_rules::battle::journey::BorrowedOperator::checked(&offered, &friend["assistChar"]),
        Err(reply) if reply.status() == StatusCode::BAD_REQUEST => None,
        Err(reply) => return Err(reply),
    };
    // Keep the original request fingerprint, including selected skills and modules.
    let request = serde_json::to_vec(friend).map_err(|_| bad_request())?;
    // A system training loan is never a recipient of player social credit.
    let provider_uid = (!local).then(|| identity.uid.to_owned());
    let provider_is_friend = provider_uid
        .as_ref()
        .is_some_and(|provider| state.social.read(|social| social.has_friend(uid, provider)));
    let native_assist = Some(NativeQuestAssist {
        request_key: format!("{:x}", Sha256::digest(request)),
        stale: build.is_none() || friend["isFriend"].as_bool().is_some_and(|flag| flag != provider_is_friend),
        build,
    });
    Ok(BattleAssist {
        assist_friend: Some(if identity.template.is_empty() {
            identity.char_id
        } else {
            identity.template
        }.to_owned()),
        provider_uid,
        provider_is_friend,
        native_assist,
    })
}

impl PostContext<'_> {
    pub(in crate::server) async fn start_battle_with_assist<C>(
        self,
        friend: &serde_json::Value,
        command: impl FnOnce(BattleAssist) -> C,
    ) -> PlayerResponse
    where
        C: dtnext_shard::PlayerOperation<Output = dtnext_shard::ShardReply>,
    {
        let player = self.player();
        let assist = match resolve_battle_assist(self.state, player.uid, player.now, friend).await {
            Ok(assist) => assist,
            Err(response) => return response,
        };
        if assist.native_assist.as_ref().is_some_and(|assist| assist.stale) {
            return bad_request();
        }
        player.execute(command(assist)).await
    }

    pub(in crate::server) async fn finish_battle(
        self,
        mode: &'static str,
        command: impl dtnext_shard::PlayerOperation<Output = dtnext_shard::ShardReply>,
    ) -> PlayerResponse {
        let now = self.now;
        let out = self.player().dispatch(command).await;
        if matches!(&out, Some(Ok(_))) && social::social_drain(self.state, &self.uid, now).await.is_err() {
            tracing::warn!(uid = %self.uid, mode, "battle assist credit delivery deferred");
        }
        shard_reply(out, self.endpoint.status)
    }

    pub(in crate::server) async fn execute_with_assist_id<C>(
        self,
        friend: &serde_json::Value,
        command: impl FnOnce(Option<String>) -> C,
    ) -> PlayerResponse
    where
        C: dtnext_shard::PlayerOperation<Output = dtnext_shard::ShardReply>,
    {
        let assist = start_battle_assist(friend);
        if !friend.is_null() && assist.is_none() {
            return bad_request();
        }
        self.player().execute(command(assist)).await
    }

    pub(in crate::server) async fn execute_with_assist<C>(
        self,
        friend: &serde_json::Value,
        command: impl FnOnce(serde_json::Value) -> C,
    ) -> PlayerResponse
    where
        C: dtnext_shard::PlayerOperation<Output = dtnext_shard::ShardReply>,
    {
        let player = self.player();
        let snapshot = if friend.is_null() {
            serde_json::Value::Null
        } else {
            let identity = match parse_native_assist(player.uid, friend) {
                Ok(identity) => identity,
                Err(response) => return response,
            };
            match load_assist_snapshot(self.state, player.now, &identity).await {
                Ok(snapshot) => snapshot,
                Err(response) => return response,
            }
        };
        player.execute(command(snapshot)).await
    }
}

fn parse_native_assist<'a>(
    uid: &str,
    friend: &'a serde_json::Value,
) -> Result<NativeAssistIdentity<'a>, PlayerResponse> {
    use serde_json::Value;

    let provider_uid = friend["uid"]
        .as_str()
        .filter(|provider| !provider.is_empty() && *provider != uid)
        .ok_or_else(bad_request)?;
    let slot = friend["assistSlotIndex"]
        .as_u64()
        .and_then(|slot| usize::try_from(slot).ok())
        .ok_or_else(bad_request)?;
    let requested = &friend["assistChar"];
    let char_id = requested["charId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(bad_request)?;
    let current_tmpl = match &requested["currentTmpl"] {
        Value::Null => "",
        Value::String(id) => id.as_str(),
        _ => return Err(bad_request()),
    };
    Ok(NativeAssistIdentity { uid: provider_uid, slot, char_id, template: current_tmpl })
}

fn load_local_quest_assist(
    state: &ServerState,
    uid: &str,
    identity: &NativeAssistIdentity<'_>,
) -> Result<serde_json::Value, PlayerResponse> {
    if identity.slot != 0 || !identity.template.is_empty()
        || identity.uid.strip_prefix(dtnext_rules::social::LOCAL_QUEST_ASSIST_PREFIX) != Some(identity.char_id)
    {
        return Err(bad_request());
    }
    let catalog = state.local_quest_assists(uid).ok_or_else(bad_request)?;
    catalog.professions.values().flatten()
        .find(|profile| profile["uid"].as_str() == Some(identity.uid))
        .map(|profile| profile["assistCharList"][0].clone())
        .ok_or_else(bad_request)
}

async fn load_assist_snapshot(
    state: &ServerState,
    now: i64,
    identity: &NativeAssistIdentity<'_>,
) -> Result<serde_json::Value, PlayerResponse> {
    let bytes = social::social_profile(state, now, identity.uid).await?;
    let mut profile: serde_json::Value = dtnext_json::from_slice(&bytes).map_err(|_| service_unavailable())?;
    profile.get_mut("assistCharList")
        .and_then(serde_json::Value::as_array_mut)
        .and_then(|slots| slots.get_mut(identity.slot))
        .filter(|entry| {
            entry["charId"].as_str() == Some(identity.char_id)
                && entry["currentTmpl"].as_str().unwrap_or_default() == identity.template
        })
        .map(serde_json::Value::take)
        .ok_or_else(bad_request)
}

pub(in crate::server) async fn resolve_tower_assists(
    state: &ServerState,
    uid: &str,
    now: i64,
    requested: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, PlayerResponse> {
    use serde_json::Value;

    if requested.is_null() {
        return Ok(Vec::new());
    }
    let requested = requested.as_array().ok_or_else(bad_request)?;
    let identities = requested
        .iter()
        .map(|entry| {
            let provider = entry["uid"]
                .as_str()
                .filter(|provider| !provider.is_empty() && *provider != uid)
                .ok_or_else(bad_request)?;
            let char_id = entry["charId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(bad_request)?;
            let template_id = match &entry["templateId"] {
                Value::Null => "",
                Value::String(id) => id,
                _ => return Err(bad_request()),
            };
            Ok((provider, char_id, template_id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let providers = identities.iter().map(|(uid, _, _)| *uid);
    let profiles = social::social_profiles(state, now, providers).await?;
    identities
        .into_iter()
        .zip(profiles)
        .map(|((provider, char_id, template_id), profile)| {
            let mut profile: Value = dtnext_json::from_slice(&profile).map_err(|_| service_unavailable())?;
            let mut character = profile.get_mut("assistCharList")
                .and_then(Value::as_array_mut)
                .and_then(|entries| {
                    entries.iter_mut().find(|entry| {
                        entry["charId"].as_str() == Some(char_id)
                            && (template_id.is_empty() || entry["tmpl"].get(template_id).is_some())
                    })
                })
                .map(Value::take)
                .ok_or_else(bad_request)?;
            character["uid"] = Value::String(provider.to_owned());
            character["templateId"] = Value::String(template_id.to_owned());
            character["skin"] = character["skinId"].clone();
            character["defaultSkillIndex"] = character["skillIndex"].clone();
            if let Some(templates) = character.get_mut("tmpl").and_then(Value::as_object_mut) {
                for template in templates.values_mut().filter_map(Value::as_object_mut) {
                    if let Some(skin) = template.get("skinId").cloned() {
                        template.insert("skin".to_owned(), skin);
                    }
                    if let Some(skill) = template.get("skillIndex").cloned() {
                        template.insert("defaultSkillIndex".to_owned(), skill);
                    }
                }
            }
            Ok(character)
        })
        .collect()
}

/// 普通开战的助战形态来自 SquadFriendData.assistChar，实例号与本方编队无关。
fn start_battle_assist(friend: &serde_json::Value) -> Option<String> {
    use serde_json::Value;

    if let Some(char) = friend.get("assistChar") {
        return ["currentTmpl", "charId"]
            .into_iter()
            .filter_map(|field| char.get(field).and_then(Value::as_str))
            .find(|id| !id.is_empty())
            .map(str::to_owned);
    }
    friend
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| friend.get("charInstId")?.as_i64().map(|id| id.to_string()))
}
