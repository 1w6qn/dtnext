use super::*;

pub(in crate::server) struct BattleAssist {
    pub(in crate::server) assist_friend: Option<String>,
    pub(in crate::server) provider_uid: Option<String>,
    pub(in crate::server) provider_is_friend: bool,
    pub(in crate::server) native_assist: Option<dtnext_shard::NativeQuestAssist>,
}

struct NativeAssistIdentity<'a> {
    uid: &'a str,
    slot: usize,
    char_id: &'a str,
    template: &'a str,
}

pub(in crate::server) async fn resolve_battle_assist(
    state: &ServerState,
    uid: &str,
    friend: &serde_json::Value,
) -> Result<BattleAssist, Response<Full<Bytes>>> {
    let provider_uid = ["uid", "friendId"]
        .into_iter()
        .filter_map(|key| friend.get(key))
        .find_map(|value| {
            value
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .or_else(|| value.as_u64().map(|id| id.to_string()))
        });
    let mut provider_is_friend = false;
    let mut native_assist = None;
    let assist_friend = if friend.get("assistSlotIndex").is_some() || friend.get("assistChar").is_some() {
        use sha2::{Digest, Sha256};

        let identity = parse_native_assist(uid, friend)?;
        let stale = match load_assist_snapshot(state, &identity).await {
            Ok(_) => false,
            Err(reply) if reply.status() == StatusCode::BAD_REQUEST => true,
            Err(reply) => return Err(reply),
        };
        // 指纹覆盖整个原生快照，包括选中技能/模组；仅原请求可读回回执。
        let request = serde_json::to_vec(friend).map_err(|_| bad_request())?;
        native_assist = Some(dtnext_shard::NativeQuestAssist {
            request_key: format!("{:x}", Sha256::digest(request)),
            stale,
        });
        Some(if identity.template.is_empty() { identity.char_id } else { identity.template }.to_owned())
    } else {
        if let Some(provider) = provider_uid.as_ref() {
            if provider == uid {
                return Err(bad_request());
            }
            social::social_profiles(state, std::slice::from_ref(provider)).await?;
        }
        start_battle_assist(friend)
    };
    if let Some(provider) = provider_uid.as_ref() {
        provider_is_friend = state.social().read(|social| social.has_friend(uid, provider));
    }
    Ok(BattleAssist {
        assist_friend,
        provider_uid,
        provider_is_friend,
        native_assist,
    })
}

pub(in crate::server) async fn resolve_assist_snapshot(
    state: &ServerState,
    uid: &str,
    friend: &serde_json::Value,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    use serde_json::Value;

    if friend.is_null() {
        return Ok(Value::Null);
    }
    let identity = parse_native_assist(uid, friend)?;
    load_assist_snapshot(state, &identity).await
}

fn parse_native_assist<'a>(
    uid: &str,
    friend: &'a serde_json::Value,
) -> Result<NativeAssistIdentity<'a>, Response<Full<Bytes>>> {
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

async fn load_assist_snapshot(
    state: &ServerState,
    identity: &NativeAssistIdentity<'_>,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let profiles = social::social_profiles(state, &[identity.uid.to_owned()]).await?;
    let profile = profiles.first().ok_or_else(service_unavailable)?;
    let profile: serde_json::Value = dtnext_json::from_slice(profile).map_err(|_| service_unavailable())?;
    profile["assistCharList"]
        .as_array()
        .and_then(|slots| slots.get(identity.slot))
        .filter(|entry| {
            entry["charId"].as_str() == Some(identity.char_id)
                && entry["currentTmpl"].as_str().unwrap_or_default() == identity.template
        })
        .cloned()
        .ok_or_else(bad_request)
}

pub(in crate::server) async fn resolve_tower_assists(
    state: &ServerState,
    uid: &str,
    requested: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, Response<Full<Bytes>>> {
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
    let providers: Vec<_> = identities.iter().map(|(uid, _, _)| (*uid).to_owned()).collect();
    let profiles = social::social_profiles(state, &providers).await?;
    identities
        .into_iter()
        .zip(profiles)
        .map(|((provider, char_id, template_id), profile)| {
            let profile: Value = dtnext_json::from_slice(&profile).map_err(|_| service_unavailable())?;
            let mut character = profile["assistCharList"]
                .as_array()
                .and_then(|entries| {
                    entries.iter().find(|entry| {
                        entry["charId"].as_str() == Some(char_id)
                            && (template_id.is_empty() || entry["tmpl"].get(template_id).is_some())
                    })
                })
                .cloned()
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
pub(in crate::server) fn start_battle_assist(friend: &serde_json::Value) -> Option<String> {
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
