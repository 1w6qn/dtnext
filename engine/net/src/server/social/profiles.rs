use super::*;

pub(super) async fn profile_list<'a>(
    ctx: &PostContext<'_>,
    ids: &'a [String],
) -> Result<Vec<(&'a str, Bytes)>, PlayerResponse> {
    social_profiles_for(ctx, ids, Arc::default(), None).await
}

pub(super) fn profile_ids(rows: &[(&str, Bytes)]) -> Result<Vec<u8>, PlayerResponse> {
    let ids = rows.iter().map(|(uid, _)| *uid).collect::<Vec<_>>();
    serde_json::to_vec(&ids).map_err(|_| service_unavailable())
}

pub(in super::super) async fn social_profile(
    state: &ServerState,
    now: i64,
    uid: &str,
) -> Result<Bytes, PlayerResponse> {
    let reply = query_shard(state, uid, now, player_ops::social::SocialProfile {
        context: None,
        sort_keys: Arc::default(),
        nickname: None,
    }).await?;
    Ok(reply.bytes)
}

pub(in super::super) async fn social_profiles<'a>(
    state: &ServerState,
    now: i64,
    uids: impl Iterator<Item = &'a str>,
) -> Result<Vec<Bytes>, PlayerResponse> {
    let mut profiles = Vec::with_capacity(uids.size_hint().0);
    for uid in uids {
        profiles.push(social_profile(state, now, uid).await?);
    }
    Ok(profiles)
}

pub(super) async fn social_profiles_for<'a>(
    ctx: &PostContext<'_>,
    uids: &'a [String],
    sort_keys: Arc<[String]>,
    nickname: Option<Arc<(String, String)>>,
) -> Result<Vec<(&'a str, Bytes)>, PlayerResponse> {
    let state = ctx.state;
    let now = ctx.now;
    let phase_now = ctx.clock.phase_time_seconds();
    let context = Arc::new(query_shard(state, &ctx.uid, now, player_ops::social::SocialContext { phase_now }).await?);
    let mut profiles = Vec::with_capacity(if nickname.is_some() { 0 } else { uids.len() });
    let fetch = |uid: &'a String| send_to_shard(state, uid, now, player_ops::social::SocialProfile {
        context: Some(Arc::clone(&context)),
        sort_keys: Arc::clone(&sort_keys),
        nickname: nickname.clone(),
    });
    let mut collect = |uid: &'a String, out: Option<dtnext_shard::ShardResult>| {
        match out.ok_or_else(service_unavailable)? {
            Ok(reply) if nickname.is_some() && reply.bytes.is_empty() => {}
            Ok(reply) => profiles.push((uid.as_str(), reply.bytes)),
            // SocialProfile 的 400 表示账号不存在；实际分片/存储故障不能丢掉。
            Err(err) if err.status == 400 => {}
            Err(err) => return Err(shard_error(err)),
        }
        Ok(())
    };
    for batch in uids.chunks(if nickname.is_some() { 16 } else { 1 }) {
        if let [uid] = batch {
            collect(uid, fetch(uid).await)?;
        } else {
            let replies = futures_util::future::join_all(batch.iter().map(&fetch)).await;
            for (uid, out) in batch.iter().zip(replies) {
                collect(uid, out)?;
            }
        }
    }
    Ok(profiles)
}

pub(super) fn encode_json_array_from_fragments(items: &[(&str, Bytes)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + items.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() + items.len());
    out.push(b'[');
    for (index, (_, item)) in items.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(item);
    }
    out.push(b']');
    out
}

pub(super) fn project_profiles(
    rows: &[(&str, Bytes)],
    keys: &[impl AsRef<str>],
) -> Result<Vec<Value>, PlayerResponse> {
    rows.iter().map(|(uid, bytes)| {
        let profile = dtnext_json::from_slice(bytes).map_err(|_| service_unavailable())?;
        Ok(profile_pick(uid, &profile, keys))
    }).collect()
}

pub(super) fn profile_pick(uid: &str, profile: &Value, keys: &[impl AsRef<str>]) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("uid".to_string(), uid.into());
    for key in keys {
        let key = key.as_ref();
        if key.starts_with("activity.") {
            let parts: Vec<_> = key.split('.').collect();
            if parts.len() == 3 {
                if let Some(value) = profile
                    .get("activity")
                    .and_then(|v| v.get(parts[1]))
                    .and_then(|v| v.get(parts[2]))
                {
                    let activity = out
                        .entry("activity".to_string())
                        .or_insert_with(|| json!({}));
                    if let Some(object) = activity.as_object_mut() {
                        let family = object
                            .entry(parts[1].to_string())
                            .or_insert_with(|| json!({}));
                        if let Some(object) = family.as_object_mut() {
                            object.insert(parts[2].to_string(), value.clone());
                        }
                    }
                }
            }
            continue;
        }
        if let Some(value) = profile.get(key) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    Value::Object(out)
}

pub(super) fn project_multiplay_presence(
    state: &ServerState,
    uid: &str,
    profile: &mut Value,
    activities: &[&str],
    now: i64,
) {
    let gateway = &state.multiplay_v3;
    for activity in activities {
        let remaining = gateway.room_presence(uid, activity);
        profile["activity"]["MULTIPLAY_V3"][*activity] = json!({
            "inBattle": remaining.is_some(),
            "battleExpire": remaining.map_or(0, |seconds| now.saturating_add(seconds)),
        });
    }
}

// 2.8.01 sends an ordered list. Earlier clients send one selection.
pub(super) fn card_medal_boards(
    req: dtnext_contract::request::SetCardShowMedalRequest,
) -> Option<Vec<dtnext_rules::MedalBoardChoice>> {
    use dtnext_rules::MedalBoardChoice;
    if req.medal_board_list.is_null() {
        let board_type = req.board_type?;
        if board_type == "EMPTY" {
            return Some(Vec::new());
        }
        return Some(vec![MedalBoardChoice {
            board_type,
            custom_index: req.custom_index.unwrap_or_default(),
            template_group: req.template_group.unwrap_or_default(),
        }]);
    }
    if req.board_type.is_some() || req.custom_index.is_some() || req.template_group.is_some() {
        return None;
    }
    fn optional_text(value: Option<&Value>) -> Option<String> {
        match value {
            None | Some(Value::Null) => Some(String::new()),
            Some(v) => v.as_str().map(str::to_owned),
        }
    }
    let list = req.medal_board_list.as_array()?;
    list.iter().map(|row| {
        let row = row.as_object()?;
        let tag = row.get("type")?;
        let board_type = match tag.as_i64() {
            Some(0) => "EMPTY",
            Some(1) => "CUSTOM",
            Some(2) => "TEMPLATE",
            _ => tag.as_str()?,
        };
        Some(MedalBoardChoice {
            board_type: board_type.to_owned(),
            custom_index: optional_text(row.get("customIndex"))?,
            template_group: optional_text(row.get("templateGroup"))?,
        })
    }).collect()
}
