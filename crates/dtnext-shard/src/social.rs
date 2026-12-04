//! 社交领域分片适配：社交事件、好友名片、消息板与拜访。

use super::*;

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
        self.social_command(uid, now, "refresh", &serde_json::Value::Null, false)?;
        Ok(())
    }

    pub(super) fn social_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &serde_json::Value,
        take_delta: bool,
    ) -> ShardResult {
        let package = self
            .resources.package
            .clone()
            .ok_or_else(|| ShardError::internal("社交内容包未加载"))?;
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let no_change = match action {
            "flag" => args
                .get("hasRequest")
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| {
                    player
                        .player
                        .get_i64(&["pushFlags", "hasFriendRequest"])
                        .unwrap_or(0)
                        == i64::from(flag)
                }),
            "receive" => args
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| {
                    player
                        .player
                        .get(&["dnExt", "socialReceipts", id])
                        .is_some()
                }),
            "ack" => args
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| player.player.get(&["dnExt", "socialOutbox", id]).is_none()),
            _ => false,
        };
        if no_change && !take_delta {
            return Ok(ShardReply {
                bytes: Bytes::from_static(
                    b"{\"data\":null,\"delta\":{\"modified\":{},\"deleted\":{}}}",
                ),
                gzip: false,
            });
        }
        let mut prepared = player.player.fork();
        let data = match dtnext_rules::building_events::apply(
            &mut prepared,
            &package,
            uid,
            now,
            action,
            args,
        )
        .map_err(ShardError::from)?
        {
            Some(data) => data,
            None => {
                dtnext_rules::social_events::apply(&mut prepared, &package, uid, now, action, args)
                    .map_err(ShardError::from)?
            }
        };
        let parts = persist::changed_partitions(&mut player.player, &mut prepared);
        if !parts.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({"version":1,"partitions":parts}))
                .map_err(|e| ShardError::internal(e.to_string()))?;
            let store = self
                .store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("社交写入需要可用的持久化日志"))?;
            store
                .append_checked(now, uid, persist::OP_SOCIAL_COMMIT, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared player");
            player.publish_state(prepared);
        }
        let delta = if take_delta {
            self.players
                .get_mut(uid)
                .expect("prepared player")
                .take_delta_part()
        } else {
            String::from_utf8_lossy(EMPTY_DELTA).into_owned()
        };
        let delta: serde_json::Value = serde_json::from_str(&format!("{{{delta}}}"))
            .or_else(|_| serde_json::from_str(&delta))
            .map_err(|e| ShardError::internal(e.to_string()))?;
        let bytes = serde_json::to_vec(&serde_json::json!({"data":data,"delta":delta}))
            .map_err(|e| ShardError::internal(e.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    pub(super) fn social_read(&mut self, uid: &str, now: i64) -> ShardResult {
        if !self.players.contains_key(uid) {
            self.social_profile(uid, true, None, &[])?;
        } else {
            self.touch_resident_player(uid);
        }
        let player = self.players.get_mut(uid).expect("existing player");
        let context =
            dtnext_rules::social_profile::social_profile_context(&mut player.player, uid, now);
        let outbox = dtnext_rules::ext::ext_get(&mut player.player, &["socialOutbox"])
            .unwrap_or_else(|| serde_json::json!({}));
        let pending = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"]);
        let last = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "lastBattle"]);
        let bytes=serde_json::to_vec(&serde_json::json!({"context":context,"outbox":outbox,"pendingBattle":pending,"lastBattle":last})).map_err(|e|ShardError::internal(e.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    pub(super) fn social_player_ids(&self) -> ShardResult {
        let mut ids = std::collections::BTreeSet::new();
        ids.extend(self.players.keys().cloned());
        if let Some(store) = self.store.as_ref() {
            ids.extend(store.player_ids().map_err(anyhow_to_shard)?);
        }
        let bytes =
            serde_json::to_vec(&ids).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    pub(super) fn social_friend_limit(&mut self, uid: &str) -> ShardResult {
        if !self.players.contains_key(uid) {
            let known = match self.store.as_ref() {
                Some(store) => store.has_player(uid).map_err(anyhow_to_shard)?,
                None => false,
            };
            if !known {
                return Err(ShardError::from(RuleError::bad_request("玩家不存在")));
            }
        }
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let limit = dtnext_rules::meeting_board::friend_limit(package.as_deref(), &mut player.player);
        Ok(ShardReply {
            bytes: Bytes::from(limit.to_string()),
            gzip: false,
        })
    }

    pub(super) fn social_profile(
        &mut self,
        uid: &str,
        require_existing: bool,
        context: Option<&dtnext_rules::social_profile::SocialProfileContext>,
        sort_keys: &[String],
    ) -> ShardResult {
        if require_existing && !self.players.contains_key(uid) {
            // 详情查询不能把任意陌生 uid 伪装成种子账号。已有账号走正常恢复路径，
            // 读出快照和 WAL 的最新状态；不记登录/同步操作，也不写业务 WAL。
            let known = match self.store.as_ref() {
                Some(store) => store.has_player(uid).map_err(anyhow_to_shard)?,
                None => false,
            };
            if !known {
                return Err(ShardError::from(RuleError::bad_request("玩家不存在")));
            }
            self.player_mut(uid).map_err(anyhow_to_shard)?;
        } else {
            self.touch_resident_player(uid);
        }
        let mut profile = match self.players.get_mut(uid) {
            Some(player) => {
                let mut view = match context {
                    Some(context) => dtnext_rules::social_profile::social_profile_for(
                        &mut player.player,
                        uid,
                        context,
                        self.resources.package.as_deref(),
                    ),
                    None => dtnext_rules::social_profile::social_profile_with_package(
                        &mut player.player, uid, self.resources.package.as_deref(),
                    ),
                };
                if let Some(package) = self.resources.package.as_ref() {
                    dtnext_rules::social_profile::project_amiya_assist_templates(
                        &mut player.player, package, &mut view,
                    );
                    view["activity"] = dtnext_rules::social_sort::social_sort_activity(
                        &mut player.player,
                        package,
                        sort_keys,
                        |state, family, id| {
                            let context = context?;
                            if family == "AUTOCHESS_SEASON" {
                                let (active_id, _) = self.resources.autochess_season.as_ref()?.active_version(context.now)?;
                                if active_id != id {
                                    return None;
                                }
                                let rooms = self.resources.autochess_rooms.as_ref()?;
                                let expire = rooms.public_battle_expire(uid, id, context.now).ok()?;
                                return Some(dtnext_rules::social_sort::battle_presence(expire));
                            }
                            crate::team_quest::public_view(state, &self.resources, id, uid, context.now)
                        },
                    );
                }
                view
            }
            None => {
                // 非驻留账号统一回退到种子基线（见 profile_baseline 注释）；模板只建一次。
                if self.profile_baseline.is_none() {
                    let mut state = self.seed.load().map_err(anyhow_to_shard)?;
                    self.profile_baseline = Some(dtnext_rules::social_profile::social_profile_with_package(
                        &mut state, uid, self.resources.package.as_deref(),
                    ));
                }
                self.profile_baseline
                    .clone()
                    .unwrap_or(serde_json::Value::Null)
            }
        };
        // 名片里的 uid 必须是被查询账号，而不是种子存档里的 status.uid。
        if let Some(object) = profile.as_object_mut() {
            object.insert(
                "uid".to_string(),
                serde_json::Value::String(uid.to_string()),
            );
        }
        let bytes =
            serde_json::to_vec(&profile).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    pub(super) fn set_push_flag(
        &mut self,
        uid: &str,
        now: i64,
        key: &str,
        value: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "key": key, "value": value });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_PUSH_FLAG, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_push_flag_response(key, value)
    }

    pub(super) fn message_board_snapshot(&mut self, uid: &str, now: i64) -> ShardResult {
        if !self.players.contains_key(uid)
            && !self.store.as_ref().map(|s|s.has_player(uid)).transpose().map_err(anyhow_to_shard)?.unwrap_or(false) {
            return Err(RuleError::bad_request("玩家不存在").into());
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let board = dtnext_rules::others_message_board_content(&mut player.player, now);
        let visitors: Vec<_> = board.this_week.iter().map(|v| dtnext_rules::meeting_board::public_board_visitor(v, true)).collect();
        let bytes = serde_json::to_vec(&visitors).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply { bytes: Bytes::from(bytes), gzip: false })
    }

    pub(super) fn visit_building(&mut self, uid: &str, now: i64, friend_id: &str) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "friendId": friend_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_VISIT_BUILDING, &payload);
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.visit_building_response(now, friend_id, package.as_deref())
    }
}
