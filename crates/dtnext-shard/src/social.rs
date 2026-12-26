use crate::player_ops::social::{SocialCommandResult, SocialOutboxEntry, SocialProfileContext};
use dtnext_ops::control::{PlayerList, PlayerListEntry};
use super::*;

struct AssistBatch(Vec<(usize, String)>);

impl crate::execution::Operation for AssistBatch {
    type Output = Vec<(usize, serde_json::Value)>;
    const PERIODS: crate::execution::Periods = crate::execution::Periods::Skip;

    fn run(self, worker: &mut ShardWorker, _uid: &str, _now: i64) -> ShardResult<Self::Output> {
        let package = worker.resources.package.clone();
        let mut profiles = Vec::new();
        for (index, uid) in self.0 {
            let Some(player) = worker.find_social_player(&uid)? else { continue };
            if let Some(profile) = dtnext_rules::social_profile::assist_profile(&mut player.player, package.as_deref()) {
                profiles.push((index, profile));
            }
        }
        Ok(profiles)
    }
}

impl ShardRouter {
    pub async fn assist_profiles(
        &self, uids: &[&str], now: i64,
    ) -> Result<ShardResult<Vec<(usize, serde_json::Value)>>, ShardDispatchError> {
        let mut groups = std::collections::BTreeMap::new();
        for (index, &uid) in uids.iter().enumerate() {
            groups.entry(self.shard_id_for(uid)).or_insert_with(Vec::new).push((index, uid));
        }
        // 单次占用分片的时间有界。各片先入队，最后按候选顺序合并，保留星标与轮转优先级。
        let mut replies = Vec::with_capacity(groups.len());
        for group in groups.values() {
            for chunk in group.chunks(16) {
                let uid = chunk[0].1;
                let batch = AssistBatch(chunk.iter().map(|&(i, id)| (i, id.to_owned())).collect());
                replies.push(self.handle_for(uid).enqueue_operation(uid, now, batch).await?);
            }
        }
        let mut profiles = Vec::new();
        for reply in replies {
            match reply.await.map_err(|_| ShardDispatchError::ReplyLost)? {
                Ok(batch) => profiles.extend(batch),
                Err(error) => return Ok(Err(error)),
            }
        }
        profiles.sort_unstable_by_key(|(index, _)| *index);
        Ok(Ok(profiles))
    }
}

pub(super) fn record_battle_assist(
    state: &mut PlayerState,
    package: Option<&Package>,
    uid: &str,
    now: i64,
    pending: Option<&serde_json::Value>,
    outcome: &dtnext_rules::StandardBattleFinishOutcome,
) -> Result<bool, ShardError> {
    if !outcome.applied || outcome.complete_state < 2 || !outcome.assist_friend
        || outcome.is_practice || outcome.is_replay
    {
        return Ok(false);
    }
    let (Some(package), Some(pending)) = (package, pending) else { return Ok(false); };
    let Some(battle_id) = pending["battleId"].as_str().filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let provider = pending["providerUid"].as_str().filter(|provider| {
        pending["providerIsFriend"].as_bool() == Some(true) && !provider.is_empty() && *provider != uid
    });
    dtnext_rules::social_events::apply(
        state, package, uid, now, "assist", &serde_json::json!({ "event": battle_id, "target": provider }),
    )?;
    Ok(true)
}

impl ShardWorker {
    pub(super) fn prepare_social_period(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.is_none() {
            return Ok(());
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let day = dtnext_rules::reset::game_day_key(now);
        if player
            .player
            .get_i64(&["dnExt", "socialCredit", "day"])
            .is_some_and(|saved| saved >= day)
        {
            return Ok(());
        }
        // 周期推进只更新当前玩家。跨玩家的投递和回执仍走下方持久化入口。
        self.commit_user_request_checked(uid, now, persist::OP_SOCIAL_COMMIT, |staged, package| {
            if let Some(package) = package {
                dtnext_rules::social_credit::refresh_daily(&mut staged.player, package, now)?;
            }
            Ok(())
        })
    }

    pub(super) fn social_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &serde_json::Value,
        take_delta: bool,
    ) -> ShardResult<SocialCommandResult> {
        use dtnext_store::wal::AppendDurability;
        // 收件变更和防重记录落盘后才能确认。发送端丢失 ack 时按相同事件 ID 重投。
        let durability = if matches!(action, "receive" | "gift") {
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        self.commit_required_request(
            uid, now, persist::OP_SOCIAL_COMMIT, durability, "社交写入需要可用的持久化日志",
            |candidate, package| {
                let package = package.ok_or_else(|| ShardError::internal("社交内容包未加载"))?;
                let state = &mut candidate.player;
                if !take_delta {
                    if let Some(id) = args.get("id").and_then(serde_json::Value::as_str) {
                        let duplicate = match action {
                            "receive" => state.get(&["dnExt", "socialReceipts", id]).is_some(),
                            "ack" => state.get(&["dnExt", "socialOutbox", id]).is_none(),
                            _ => false,
                        };
                        if duplicate {
                            return Ok(SocialCommandResult {
                                data: serde_json::Value::Null,
                                delta: EMPTY_DELTA.to_vec(),
                            });
                        }
                    }
                }
                let data = match dtnext_rules::building_events::apply(
                    state, package, uid, now, action, args,
                )? {
                    Some(data) => data,
                    None => dtnext_rules::social_events::apply(
                        state, package, uid, now, action, args,
                    )?,
                };
                let delta = if take_delta {
                    state.take_delta_fields(&[]).into_bytes()
                } else {
                    EMPTY_DELTA.to_vec()
                };
                Ok(SocialCommandResult { data, delta })
            },
        )
    }

    pub(super) fn existing_social_player(&mut self, uid: &str) -> ShardResult<&mut PlayerWorker> {
        self.find_social_player(uid)?
            .ok_or_else(|| RuleError::bad_request("玩家不存在").into())
    }

    fn find_social_player(&mut self, uid: &str) -> ShardResult<Option<&mut PlayerWorker>> {
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Ok(None);
        }
        self.player_mut(uid).map(Some).map_err(anyhow_to_shard)
    }

    pub(super) fn social_context(&mut self, uid: &str, now: i64, phase_now: i64) -> ShardResult<SocialProfileContext> {
        let player = self.existing_social_player(uid)?;
        Ok(dtnext_rules::social_profile::social_profile_context(&mut player.player, uid, now, phase_now))
    }

    pub(super) fn social_ready(&mut self, uid: &str, flag: bool) -> bool {
        self.players.get_mut(uid).is_some_and(|player| {
            let state = &mut player.player;
            state.get_i64(&["pushFlags", "hasFriendRequest"]).unwrap_or(0) == i64::from(flag)
                && state.object_len(&["dnExt", "socialOutbox"]).unwrap_or(0) == 0
        })
    }

    pub(super) fn social_outbox(&mut self, uid: &str) -> ShardResult<Vec<SocialOutboxEntry>> {
        // 首次同步先尝试排空发件箱，角色尚未建立时没有可投递事件。
        let Some(player) = self.find_social_player(uid)? else {
            return Ok(Vec::new());
        };
        let state = &mut player.player;
        let ids = state.object_keys(&["dnExt", "socialOutbox"]).unwrap_or_default();
        let mut ordered: Vec<_> = ids.into_iter().map(|id| {
            let ts = state.get_i64(&["dnExt", "socialOutbox", &id, "ts"]).unwrap_or(0);
            let emoji = state.get_str(&["dnExt", "socialOutbox", &id, "kind"]).as_deref() == Some("boardEmoji");
            (ts, emoji, id)
        }).collect();
        ordered.sort_unstable();
        let mut batch = Vec::with_capacity(ordered.len().min(32));
        for (_, _, id) in ordered.into_iter().take(32) {
            let event = state.get(&["dnExt", "socialOutbox", &id])
                .ok_or_else(|| ShardError::internal("社交发件箱事件缺失"))?;
            batch.push(SocialOutboxEntry { id, event });
        }
        // 助战、投票等也会在各自的业务事务中写发件箱。跨分片投递前统一同步源变更。
        if !batch.is_empty() {
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("社交投递需要可用的持久化日志"))?
                .sync_wal()
                .map_err(anyhow_to_shard)?;
        }
        Ok(batch)
    }

    pub(super) fn social_friend_access(&mut self, uid: &str) -> ShardResult<Option<bool>> {
        Ok(self.find_social_player(uid)?.map(|p| dtnext_rules::social_profile::accepts_friend_requests(&mut p.player)))
    }

    pub(super) fn social_friend_limit(&mut self, uid: &str) -> ShardResult<Option<usize>> {
        let package = self.resources.package.clone();
        self.find_social_player(uid)?
            .map(|p| dtnext_rules::meeting_board::friend_limit(package.as_deref(), &mut p.player))
            .transpose().map_err(Into::into)
    }

    pub(super) fn social_profile(
        &mut self,
        uid: &str,
        context: Option<&SocialProfileContext>,
        sort_keys: &[String],
        magazine_board_at: Option<i64>,
        nickname: Option<&(String, String)>,
    ) -> ShardResult {
        let resources = Arc::clone(&self.resources);
        let package = resources.package.as_deref();
        let state = &mut self.existing_social_player(uid)?.player;
        if let Some((name, number)) = nickname {
            use dtnext_rules::social_profile::{nickname, nickname_number};
            if nickname(state) != *name || (!number.is_empty() && nickname_number(state) != *number) {
                return Ok(ShardReply::plain(Bytes::new()));
            }
        }
        let mut profile = match context {
            Some(context) => dtnext_rules::social_profile::social_profile_for(state, uid, context, package),
            None => dtnext_rules::social_profile::social_profile_with_package(state, uid, package),
        };
        if let Some(package) = package {
            dtnext_rules::social_profile::project_amiya_assist_templates(state, package, &mut profile);
            profile["activity"] = dtnext_rules::social_sort::social_sort_activity(
                state, package, sort_keys, |state, family, id| {
                    let context = context?;
                    if family == "AUTOCHESS_SEASON" {
                        let (active_id, _) = resources.autochess_season.as_ref()?.active_version(context.now)?;
                        if active_id != id {
                            return None;
                        }
                        let rooms = resources.autochess_rooms.as_ref()?;
                        let expire = rooms.public_battle_expire(uid, id, context.phase_now).ok()?;
                        return Some(dtnext_rules::social_sort::battle_presence(expire));
                    }
                    crate::team_quest::public_view(state, &resources, id, uid, context.now)
                },
            );
        }
        if let Some(now) = magazine_board_at {
            let board = package
                .map(|pkg| dtnext_rules::gallery::public_magazine_board(state, pkg, now))
                .unwrap_or_default();
            profile["magazineBoard"] = serde_json::Value::Array(board);
        }
        let bytes = serde_json::to_vec(&profile).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply::plain(bytes))
    }

    pub(super) fn friend_request_flag(
        &mut self,
        uid: &str,
        now: i64,
        pending: bool,
        take_delta: bool,
    ) -> ShardResult {
        let path = &["pushFlags", "hasFriendRequest"];
        let flag = i64::from(pending);
        let Some(player) = self.find_social_player(uid)? else {
            return if !pending && !take_delta {
                Ok(ShardReply::plain(Bytes::new()))
            } else {
                Err(RuleError::bad_request("玩家不存在").into())
            };
        };
        if !take_delta && player.player.get_i64(path).unwrap_or(0) == flag {
            return Ok(ShardReply::plain(Bytes::new()));
        }
        self.prepare_social_period(uid, now)?;
        self.prepare_mission_period(uid, now)?;
        // 关系库收到成功回执后可删除待投记录。持久化分片在此同步落盘。
        self.commit_user_partitions(uid, now, OP_SET_PUSH_FLAG, dtnext_store::wal::AppendDurability::Sync, |candidate, _| {
            candidate.player.set_i64(path, flag).map_err(anyhow_to_shard)?;
            let bytes = if take_delta { candidate.take_delta_part().into_bytes() } else { Vec::new() };
            Ok(ShardReply::plain(bytes))
        })
    }

    pub(super) fn message_board_snapshot(&mut self, uid: &str, now: i64) -> ShardResult {
        let player = self.existing_social_player(uid)?;
        let board = dtnext_rules::others_message_board_content(&mut player.player, now);
        let visitors: Vec<_> = board.this_week.iter().map(|v| dtnext_rules::meeting_board::public_board_visitor(v, true)).collect();
        let bytes = serde_json::to_vec(&visitors).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply::plain(bytes))
    }
}

/// One ordered directory shared by the shard router and all workers. Persisted
/// IDs (including cold WAL-only imports) are loaded once before workers start.
#[derive(Default)]
pub(super) struct SocialDirectory {
    inner: std::sync::RwLock<DirectoryEntries>,
}

#[derive(Default)]
struct DirectoryEntries {
    // Keep membership per shard: a persisted UID may exist in more than one
    // shard after an operator changes the shard count. Readers see unique IDs.
    members: std::collections::BTreeSet<(String, usize)>,
    snapshot: Option<std::sync::Arc<[String]>>,
    unresolved: std::collections::BTreeSet<String>,
    names: std::collections::BTreeMap<String, String>,
    by_name: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

impl DirectoryEntries {
    fn remove_name(&mut self, uid: &str) {
        if let Some(old) = self.names.remove(uid) {
            if let std::collections::btree_map::Entry::Occupied(mut bucket) = self.by_name.entry(old) {
                bucket.get_mut().remove(uid);
                if bucket.get().is_empty() {
                    bucket.remove();
                }
            }
        }
    }
}

impl SocialDirectory {
    pub(super) fn from_stores(stores: &[Option<crate::storage::PreparedStore>]) -> anyhow::Result<Self> {
        use anyhow::Context as _;
        let mut entries = DirectoryEntries::default();
        for (shard, store) in stores.iter().enumerate() {
            if let Some(store) = store {
                // SQLite 的内部 WAL 与 redb 修复结果可能只在正式打开后可见。
                for uid in store.player_ids()
                    .with_context(|| format!("load player directory for shard {shard}"))?
                {
                    crate::router::check_owner(&uid, shard, stores.len())?;
                    entries.members.insert((uid, shard));
                }
            }
        }
        entries.unresolved = entries.members.iter().map(|(uid, _)| uid.clone()).collect();
        Ok(Self { inner: std::sync::RwLock::new(entries) })
    }

    pub(super) fn observe_name(&self, shard: usize, uid: &str, name: String) {
        let mut entries = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if entries.members.insert((uid.to_owned(), shard)) {
            entries.snapshot = None;
        }
        entries.unresolved.remove(uid);
        if entries.names.get(uid) == Some(&name) {
            return;
        }
        entries.remove_name(uid);
        if !name.is_empty() {
            entries.by_name.entry(name.clone()).or_default().insert(uid.to_owned());
        }
        entries.names.insert(uid.to_owned(), name);
    }

    pub(super) fn list_players(&self, shard: usize, prefix: &str, limit: usize) -> PlayerList {
        let directory = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let matches = directory.members.range((prefix.to_owned(), 0)..)
            .take_while(|(uid, _)| uid.starts_with(prefix))
            .filter(|(_, owner)| *owner == shard);
        let mut entries = Vec::new();
        let mut total = 0;
        for (uid, _) in matches {
            total += 1;
            if entries.len() < limit {
                entries.push(PlayerListEntry { uid: uid.clone(), shard });
            }
        }
        PlayerList { entries, total }
    }

    pub(super) fn candidates(&self, name: &str) -> Vec<String> {
        let entries = self.inner.read().unwrap_or_else(|e| e.into_inner());
        match entries.by_name.get(name) {
            Some(matched) => entries.unresolved.union(matched).cloned().collect(),
            None => entries.unresolved.iter().cloned().collect(),
        }
    }

    pub(super) fn snapshot(&self) -> std::sync::Arc<[String]> {
        if let Some(snapshot) = self.inner.read().unwrap_or_else(|e| e.into_inner()).snapshot.as_ref() {
            return snapshot.clone();
        }
        let mut entries = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if let Some(snapshot) = &entries.snapshot {
            return snapshot.clone();
        }
        let mut last = None;
        let snapshot: std::sync::Arc<[String]> = entries.members.iter().filter_map(|(uid, _)| {
            if last == Some(uid) {
                return None;
            }
            last = Some(uid);
            Some(uid.clone())
        }).collect::<Vec<_>>().into();
        entries.snapshot = Some(snapshot.clone());
        snapshot
    }
}
