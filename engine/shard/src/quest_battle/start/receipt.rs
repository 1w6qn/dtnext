use super::*;

impl StartEntry<'_> {
    pub(super) fn receipt_key(&self) -> Option<Value> {
        if self.act24_id.is_some() {
            return None;
        }
        let key = json!([
            self.start_ts,
            self.stage,
            self.options.use_practice_ticket,
            self.squad,
            self.options.assist_friend,
            self.provider_uid,
            self.options.is_replay,
            self.options.is_retro,
            self.six_star_tags,
        ]);
        // 代理首战丢包可重取原战斗号，模式或场数变化不能命中。续战另建凭证，不沿用首战回执。
        Some(match self.auto_deploy {
            None => key,
            Some(AutoDeploy::Continuous(times)) => {
                Value::Array(vec![key, "continuous".into(), times.into()])
            }
            Some(AutoDeploy::Multiple(times)) => {
                Value::Array(vec![key, "multiple".into(), times.into()])
            }
        })
    }

    fn same_assist(&self, pending: &Value) -> bool {
        match pending["startAssistKey"].as_str() {
            Some(key) => self
                .native_assist
                .is_some_and(|assist| assist.request_key == key),
            // 无助战标识的回执仍须通过当前助战校验。
            None => !self.stale_assist(),
        }
    }

    pub(super) fn success_reply(
        &self,
        state: &mut PlayerState,
        outcome: &Outcome,
        battle_id: &[u8],
        key: Option<Value>,
    ) -> ShardResult {
        let Some(key) = key else {
            return Ok(ShardWorker::start_reply(
                outcome,
                battle_id,
                true,
                &state.take_delta_fields(&[]),
            ));
        };
        // 回执只写 dnExt，缓存和本次响应可以共用同一份客户端增量。
        let delta = state.take_delta_json();
        let part = delta
            .as_deref()
            .and_then(player::delta_fields_from_envelope)
            .unwrap_or(r#""modified":{},"deleted":{}"#);
        let reply = ShardWorker::start_reply(outcome, battle_id, false, part);
        set_pending(state, "startKey", key)?;
        set_pending(state, "startOutcome", json!(outcome))?;
        set_pending(
            state,
            "startDelta",
            delta.map_or(Value::Null, Value::String),
        )?;
        if let Some(assist) = self.native_assist {
            if let Some(build) = &assist.build {
                ext_write(state, &["battle", "pendingBattle", "verifiedBorrow"], build)?;
            }
            set_pending(state, "startAssistKey", json!(&assist.request_key))?;
        }
        Ok(reply)
    }
}

impl ShardWorker {
    pub(super) fn previous_quest_start(
        &mut self,
        uid: &str,
        entry: &StartEntry<'_>,
        key: &Value,
    ) -> ShardResult<Option<ShardReply>> {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let login_time = dtnext_rules::login_time_of(&mut player.player);
        let Some(pending) =
            ext_get(&mut player.player, &["battle", "pendingBattle"]).filter(|pending| {
                pending["entry"].as_str() == Some("quest")
                    && pending.pointer("/act24side/activityId").is_none()
                    && pending["loginTime"].as_i64() == Some(login_time)
            })
        else {
            return Ok(None);
        };
        let settled = pending["settled"].as_i64() == Some(1);
        let same_start = pending.get("startKey") == Some(key) && entry.same_assist(&pending);
        if !settled && same_start {
            let outcome: Outcome = serde::Deserialize::deserialize(&pending["startOutcome"])
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let delta = pending["startDelta"].as_str();
            return self
                .quest_battle_start_receipt(uid, &outcome, delta)
                .map(Some);
        }
        if !entry.stale_assist() && (!settled || (same_start && entry.start_ts.is_some())) {
            return self
                .quest_battle_start_receipt(uid, &rejected(), None)
                .map(Some);
        }
        Ok(None)
    }

    fn quest_battle_start_receipt(
        &mut self,
        uid: &str,
        outcome: &Outcome,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let battle_id = serde_json::to_vec(&outcome.battle_id)?;
        let part = self.quest_reply_delta(uid, cached_delta)?;
        Ok(Self::start_reply(outcome, &battle_id, false, &part))
    }

    pub(super) fn start_reply(
        outcome: &Outcome,
        battle_id: &[u8],
        act24: bool,
        part: &str,
    ) -> ShardReply {
        if act24 {
            return ShardReply::plain(response::activity_battle_act24side_battle_start_body(
                outcome.result,
                battle_id,
                outcome.ap_fail_return,
                outcome.is_ap_protect != 0,
                outcome.in_ap_protect_period,
                outcome.notify_power_score_not_enough_if_failed,
                part.as_bytes(),
            ));
        }
        ShardReply::plain(response::combat_quest_battle_start_body(
            outcome.result,
            battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }
}
