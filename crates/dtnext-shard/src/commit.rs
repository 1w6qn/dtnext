//! 候选玩家状态的提交策略；各入口保留其既有 WAL 与失败语义。

use super::*;
use dtnext_store::wal::AppendDurability;
use crate::resources::ShardResources;

#[derive(serde::Serialize)]
struct UserCommitPayload {
    operation: u16,
    partitions: serde_json::Map<String, serde_json::Value>,
}

fn initialize_current_building_skill_scope(
    player: &mut PlayerState,
    resources: &ShardResources,
    now: i64,
) -> Result<(), ShardError> {
    if resources.package.is_none() {
        return Ok(());
    }
    building::tick_elapsed(
        player,
        building::BuildingTickResources {
            formulas: &resources.manufact_formulas,
            constants: &resources.building_constants,
            trading: &resources.trading,
            clue: &resources.clue,
            package: resources.package.as_deref(),
        },
        now,
        dtnext_rules::building_timeline::CURRENT_VERSION,
    )
    .map(|_| ())
    .map_err(anyhow_to_shard)
}

impl ShardWorker {
    pub(super) fn commit_staged_request<T>(
        &mut self,
        uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<T, ShardError>,
        before_publish: impl FnOnce(&mut Self, &mut PlayerState, T) -> ShardResult,
    ) -> ShardResult {
        let mut staged = self.player_mut(uid).map_err(anyhow_to_shard)?.fork_request();
        let result = action(&mut staged, self.resources.package.as_deref())?;
        let reply = before_publish(self, &mut staged.player, result)?;
        // 响应可能消费了既有待发 delta，即使业务值未变也要提交其发送边界。
        let player = self.players.get_mut(uid).expect("player was prepared");
        if !player.player.shares_partition(&staged.player, "status") {
            let name = dtnext_rules::social_profile::nickname(&mut staged.player);
            if name != dtnext_rules::social_profile::nickname(&mut player.player) {
                self.social_directory.observe_name(self.shard_id, uid, name);
            }
        }
        player.publish_request(staged);
        Ok(reply)
    }

    pub(super) fn append_optional_checked_json(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: &impl serde::Serialize,
    ) -> Result<(), ShardError> {
        let bytes =
            serde_json::to_vec(payload).map_err(|error| ShardError::internal(error.to_string()))?;
        self.log_record(now, uid, op, &bytes)
    }

    /// 低频写操作先在副本完成校验和响应编码，成功后才记录 WAL 并提交。
    pub(super) fn commit_user_request_checked(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_partitions(uid, now, operation, AppendDurability::Flush, action)
    }

    pub(super) fn commit_operator_growth_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        char_inst_id: i64,
        action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_staged_request(
            uid,
            move |staged, package| {
                let original = staged.player.fork();
                let stationed = building::is_stationed_instance(&mut staged.player, char_inst_id);
                let before_scope = staged.player.version();
                if stationed && package.is_some() {
                    initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
                }
                let after_scope = staged.player.version();
                let migrated = after_scope != before_scope;
                let reply = action(staged, package)?;
                if migrated && staged.player.version() == after_scope {
                    staged.player = original;
                    return action(staged, package);
                }
                Ok(reply)
            },
            |worker, staged, reply| {
                let player = worker.players.get_mut(uid).expect("player was prepared");
                let partitions = persist::changed_partitions(&mut player.player, staged);
                if !partitions.is_empty() {
                    let payload = UserCommitPayload { operation, partitions };
                    worker.append_optional_checked_json(
                        uid,
                        now,
                        persist::OP_USER_COMMIT_V2,
                        &payload,
                    )?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_user_partitions(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        durability: AppendDurability,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let Some(store) = worker.store.as_mut() else { return Ok(reply) };
            let player = worker.players.get_mut(uid).expect("player was prepared");
            let partitions = persist::changed_partitions(&mut player.player, staged);
            if !partitions.is_empty() {
                let payload = UserCommitPayload { operation, partitions };
                let full = serde_json::to_vec(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                let sparse = crate::partition_wal::encode_if_smaller(
                    operation, &mut player.player, &payload.partitions, full.len(),
                ).map_err(anyhow_to_shard)?;
                let (op, bytes) = match sparse {
                    Some(bytes) => (persist::OP_USER_COMMIT_SPARSE, bytes),
                    None => (persist::OP_USER_COMMIT_V2, full),
                };
                store.append_with_durability(now, uid, op, &bytes, durability)
                    .map_err(anyhow_to_shard)?;
            }
            Ok(reply)
        })
    }

    /// 任务域提交结果而非重算奖励：失败或无变化不落 WAL，追加成功才发布候选状态。
    pub(super) fn commit_quest_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            worker.append_quest_state(uid, now, op, staged)?;
            Ok(reply)
        })
    }

    fn append_quest_state(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        staged: &mut PlayerState,
    ) -> Result<(), ShardError> {
        let player = self.players.get_mut(uid).expect("prepared quest player");
        let parts = persist::changed_partitions(&mut player.player, staged);
        if !parts.is_empty() {
            let bytes = serde_json::to_vec(
                &serde_json::json!({"questVersion": 2, "partitions": parts}),
            )
            .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("任务持久化不可用"))?
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        Ok(())
    }

    pub(super) fn commit_checkin_story_stage(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |player, package| player.finish_story_stage_response(now, stage_id, package),
            |worker, staged, (reply, counter)| {
                if let Some(counter) = counter {
                    worker.commit_checkin_counter(
                        uid,
                        staged,
                        dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                        counter,
                        1,
                    )?;
                } else {
                    worker.append_quest_state(uid, now, OP_FINISH_STORY_STAGE, staged)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_activity_vote_request(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        taste_choice: i64,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let (counter, field) = match taste_choice {
            1 => ("sweet", "sweetVote"),
            2 => ("salty", "saltyVote"),
            _ => return self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, action),
        };
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let player = worker.players.get_mut(uid).expect("prepared vote player");
            let vote_count = |state: &mut PlayerState| {
                state
                    .get(&["activity", "CHECKIN_VS", activity_id])
                    .and_then(|value| value.get(field).and_then(serde_json::Value::as_i64))
                    .unwrap_or(0)
            };
            let increment = vote_count(staged).saturating_sub(vote_count(&mut player.player));
            if increment > 0 {
                worker.commit_checkin_counter(uid, staged, activity_id, counter, increment)?;
            } else {
                let partitions = persist::changed_partitions(&mut player.player, staged);
                if !partitions.is_empty() {
                    let payload = serde_json::json!({
                        "operation": OP_ACTIVITY_CHECKIN,
                        "partitions": partitions,
                    });
                    worker.append_optional_checked_json(
                        uid,
                        now,
                        persist::OP_USER_COMMIT_V2,
                        &payload,
                    )?;
                }
            }
            Ok(reply)
        })
    }

    /// 领奖与周期刷新写同一条已校验的分区日志，恢复时不重算旧领奖。
    pub(super) fn commit_current_mission_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, operation, |player, package| {
            if let Some(package) = package {
                dtnext_rules::mission::refresh_mission_period(&mut player.player, package, now)?;
            }
            action(player, package)
        })
    }

    pub(super) fn commit_medal_request(
        &mut self,
        uid: &str,
        now: i64,
        record: persist::MedalRecord,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, _, reply| {
            payload["missionMedalVersion"] = serde_json::json!(record.version());
            worker.append_optional_checked_json(uid, now, record as u16, &payload)?;
            Ok(reply)
        })
    }

    pub(super) fn commit_campaign_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        missing_package: &'static str,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, Vec<u8>), ShardError>,
    ) -> ShardResult {
        let package = self
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::internal(missing_package))?;
        self.commit_staged_request(
            uid,
            |staged, _| action(staged, &package),
            |worker, _, (record, body)| {
                let reply = Self::tower_bytes(body)?;
                if record {
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_prepared_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, _, reply| {
            let bytes = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            worker.log_record(now, uid, op, &bytes)?;
            Ok(reply)
        })
    }

    pub(super) fn commit_prepared_request_checked(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let player = worker.players.get(uid).expect("player was prepared");
            if staged.version() != player.player.version() {
                worker.append_optional_checked_json(uid, now, op, &payload)?;
            }
            Ok(reply)
        })
    }

    pub(super) fn commit_changed_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<(bool, ShardReply), ShardError>,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, _, (changed, reply)| {
            if changed {
                worker.append_optional_checked_json(uid, now, op, &payload)?;
            }
            Ok(reply)
        })
    }

    pub(super) fn commit_rlv2_scrap_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                action(staged, package)
            },
            |worker, _, reply| {
                worker.append_optional_checked_json(uid, now, op, &payload)?;
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_rlv2_progression_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, ShardReply), ShardError>,
    ) -> ShardResult {
        // The new opening recovery rule is activated at the same point in live and replay.
        let failure_recording_revision = op == persist::OP_RLV2_CREATE_GAME
            && payload["theme"].as_str() == Some("rogue_6");
        if failure_recording_revision {
            payload["failureRecordingRevision"] = serde_json::json!(1);
        }
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let snapshot = crate::rlv2::captures_transition(op)
                    .then(|| dtnext_rules::rlv2::PushSnapshot::capture(&mut staged.player)).flatten();
                if failure_recording_revision {
                    dtnext_rules::ext::ext_set_i64(
                        &mut staged.player,
                        &["rlv2", "failureRecordingRevision"],
                        1,
                    )?;
                }
                let (changed, reply) = action(staged, package)?;
                let reply = if changed {
                    crate::rlv2::attach_transition_pushes(reply, snapshot, &mut staged.player, package)?
                } else { reply };
                Ok((changed, reply))
            },
            |worker, _, (changed, reply)| {
                if changed {
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_building_scope_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        scope_inst: Option<i64>,
        action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_staged_request(
            uid,
            move |staged, package| {
                let should_initialize =
                    scope_inst.is_none_or(|inst| building::is_stationed_instance(&mut staged.player, inst));
                let original = staged.player.fork();
                let before_scope = staged.player.version();
                if should_initialize && package.is_some() {
                    initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
                }
                let after_scope = staged.player.version();
                let migrated = should_initialize && after_scope != before_scope;
                let reply = action(staged, package)?;
                if migrated && staged.player.version() == after_scope {
                    staged.player = original;
                    return Ok((action(staged, package)?, false));
                }
                Ok((reply, migrated))
            },
            |worker, staged, (reply, migrated)| {
                if matches!(op, persist::OP_ASSIGN_CHAR | persist::OP_BATCH_CHANGE_WORK_CHAR | persist::OP_USE_ONE_PRESET_QUEUE) {
                    let player = worker.players.get_mut(uid).expect("player was prepared");
                    let partitions = persist::changed_partitions(&mut player.player, staged);
                    if !partitions.is_empty() {
                        let payload = serde_json::json!({"operation": op, "partitions": partitions});
                        worker.append_optional_checked_json(uid, now, persist::OP_USER_COMMIT_V2, &payload)?;
                    }
                    return Ok(reply);
                }
                if migrated {
                    payload["buildingSkillScopeVersion"] = serde_json::json!(4);
                    if let Some(inst) = scope_inst {
                        payload["buildingSkillScopeInstId"] = serde_json::json!(inst);
                    }
                }
                let bytes = serde_json::to_vec(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                worker.log_record(now, uid, op, &bytes)?;
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_recycle_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
                let version = staged.player.version();
                let reply = action(staged, package)?;
                Ok((reply, staged.player.version() != version))
            },
            |worker, _, (reply, changed)| {
                if changed {
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_timed_building_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker) -> ShardResult,
    ) -> ShardResult {
        let version = crate::building::timed::Kind::from_op(op).map_or(3, |kind| kind.wal_version());
        payload["version"] = serde_json::json!(version);
        payload["buildingSkillScopeVersion"] = serde_json::json!(4);
        let resources = self.resources.clone();
        self.commit_staged_request(
            uid,
            move |staged, package| {
                let version = staged.player.version();
                if package.is_some() {
                    initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
                }
                let reply = action(staged)?;
                Ok((reply, staged.player.version() != version))
            },
            |worker, staged, (reply, changed)| {
                if changed && op == persist::OP_BUY_LABOR {
                    let player = worker.players.get_mut(uid).expect("player was prepared");
                    let partitions = persist::changed_partitions(&mut player.player, staged);
                    if !partitions.is_empty() {
                        let payload = serde_json::json!({"operation": op, "partitions": partitions});
                        worker.append_optional_checked_json(uid, now, persist::OP_USER_COMMIT_V2, &payload)?;
                    }
                } else if changed {
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    /// 寻访随机结果由准备态返回到 WAL；响应编码失败时不提交任何玩家变更。
    pub(super) fn commit_gacha_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &mut Option<serde_json::Value>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, _| {
                let mut payload = None;
                let reply = action(staged, &mut payload)?;
                Ok((reply, payload))
            },
            |worker, _, (reply, payload)| {
                if let Some(mut payload) = payload {
                    if payload.get("gachaVersion").is_none() {
                        payload["gachaVersion"] = serde_json::json!(2);
                    }
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_story_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        payload["storyReviewVersion"] = serde_json::json!(2);
        self.commit_prepared_request(uid, now, op, payload, action)
    }
}
