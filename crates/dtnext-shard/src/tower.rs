//! 保全派驻分片适配：规则调用、WAL 记录与响应组装。

use super::*;
use persist::OP_TOWER;
use serde_json::Value;

impl ShardWorker {
    pub(super) fn tower_create_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: &str,
        is_hard: bool,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let applied =
                dtnext_rules::create_game(&mut player.player, package, tower, is_hard, now)
                    .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(tower, is_hard, applied, "towerCreateGame");
            tower_plain_body(applied, &part)
        })
    }

    pub(super) fn tower_init_god_card(
        &mut self,
        uid: &str,
        now: i64,
        god_card_id: &str,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::init_god_card(&mut player.player, package, god_card_id, now)
                .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(god_card_id, "towerInitGodCard");
            tower_plain_body(true, &part)
        })
    }

    pub(super) fn tower_init_game(
        &mut self,
        uid: &str,
        now: i64,
        strategy: &str,
        tactical: &Value,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::init_game(&mut player.player, package, strategy, tactical, now)
                .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(strategy, "towerInitGame");
            tower_plain_body(true, &part)
        })
    }

    pub(super) fn tower_init_card(
        &mut self,
        uid: &str,
        now: i64,
        slots: &Value,
        assist: &Value,
        resolved_assists: &[Value],
    ) -> ShardResult {
        let slots = tower_slots(slots)?;
        self.commit_tower_request(uid, now, |player, package| {
            let applied = dtnext_rules::init_card(
                &mut player.player,
                package,
                &slots,
                assist,
                resolved_assists,
                now,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(
                slots = slots.len(),
                assist = resolved_assists.len(),
                applied,
                "towerInitCard"
            );
            tower_plain_body(applied, &part)
        })
    }

    pub(super) fn tower_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
    ) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "battleStart");
        let battle_id = training_battle_id(now, &format!("{uid}:tower:{seed}"));
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::battle_start(&mut player.player, package, stage_id, &battle_id, now)
                .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(stage_id, "towerBattleStart");
            let battle_id_json = serde_json::to_vec(&battle_id)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            Self::tower_bytes(response::tower_battle_start_body(
                0,
                &battle_id_json,
                0,
                0,
                false,
                false,
                part.as_bytes(),
                None,
            ))
        })
    }

    pub(super) fn tower_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "battleFinish");
        self.commit_tower_request(uid, now, |player, package| {
            let login_time = dtnext_rules::login_time_of(&mut player.player);
            let outcome = dtnext_rules::battle_finish(
                &mut player.player,
                package,
                login_time,
                data,
                seed,
                now,
            )
            .map_err(ShardError::from)?;
            tracing::info!(
                passed = outcome.passed,
                decrypt_failed = outcome.decrypt_failed,
                "towerBattleFinish"
            );
            let trap_json = serde_json::to_vec(
                &outcome
                    .trap
                    .iter()
                    .map(dtnext_rules::TrapInfo::to_json)
                    .collect::<Vec<_>>(),
            )
            .map_err(|err| ShardError::internal(err.to_string()))?;
            let drop_json = serde_json::to_vec(
                &outcome
                    .drop
                    .iter()
                    .map(dtnext_rules::TallyDrop::to_json)
                    .collect::<Vec<_>>(),
            )
            .map_err(|err| ShardError::internal(err.to_string()))?;
            let reward_json = serde_json::to_vec(&outcome.reward.to_json())
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let part = player.take_delta_part();
            Self::tower_bytes(response::tower_battle_finish_body(
                &drop_json,
                outcome.is_new_record,
                &trap_json,
                &reward_json,
                b"[]",
                b"\"\"",
                part.as_bytes(),
                None,
            ))
        })
    }

    pub(super) fn tower_recruit(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        char_id: &str,
        give_up: bool,
    ) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "recruit");
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::recruit(
                &mut player.player,
                package,
                group_id,
                char_id,
                give_up,
                now,
                seed,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(group_id, char_id, give_up, "towerRecruit");
            tower_plain_body(true, &part)
        })
    }

    pub(super) fn tower_choose_sub_god_card(
        &mut self,
        uid: &str,
        now: i64,
        sub_god_card_id: &str,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::choose_sub_god_card(&mut player.player, package, sub_god_card_id, now)
                .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(sub_god_card_id, "towerChooseSubGodCard");
            tower_plain_body(true, &part)
        })
    }

    pub(super) fn tower_settle_game(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let outcome = dtnext_rules::settle_game(&mut player.player, package, now)
                .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(
                cleared_layers = outcome.cleared_layers,
                granted = outcome.granted.len(),
                "towerSettleGame"
            );
            Self::tower_bytes(response::tower_settle_game_body(now, part.as_bytes(), None))
        })
    }

    pub(super) fn tower_layer_reward(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        layers: &Value,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let items =
                dtnext_rules::layer_reward(&mut player.player, package, tower, Some(layers), now)
                    .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(
                layers = layers.as_array().map(|list| list.len()).unwrap_or(0),
                items = items.len(),
                "towerLayerReward"
            );
            let js = Self::granted_items_json(&items)?;
            Self::tower_bytes(response::tower_layer_reward_body(&js, part.as_bytes(), None))
        })
    }

    pub(super) fn tower_season_mission_award(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let wanted = (!mission_ids.is_empty()).then_some(mission_ids);
            let items =
                dtnext_rules::season_mission_award(&mut player.player, package, wanted, now)
                    .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(
                mission_ids = mission_ids.len(),
                items = items.len(),
                "towerSeasonMissionAward"
            );
            let js = Self::granted_items_json(&items)?;
            Self::tower_bytes(response::tower_season_missons_award_body(
                &js,
                part.as_bytes(),
                None,
            ))
        })
    }

    pub(super) fn tower_sweep_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        is_hard: Option<bool>,
        item_id: Option<&str>,
        inst_ids: &[i64],
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let outcome = dtnext_rules::sweep_game(
                &mut player.player,
                package,
                tower,
                is_hard,
                item_id,
                inst_ids,
                now,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            tracing::info!(ok = outcome.ok, tower = %outcome.tower, "towerSweepGame");
            if !outcome.ok {
                return tower_plain_body(false, &part);
            }
            let reward = serde_json::to_vec(&outcome.reward.to_json())
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let tower_json = serde_json::to_vec(&outcome.tower)
                .map_err(|err| ShardError::internal(err.to_string()))?;
            Self::tower_bytes(response::tower_sweep_game_body(
                &reward,
                now,
                &tower_json,
                outcome.is_hard,
                outcome.best,
                part.as_bytes(),
                None,
            ))
        })
    }
    fn commit_tower_request(
        &mut self,
        uid: &str,
        now: i64,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_TOWER, |player, package| {
            let before = dtnext_rules::tower::UnlockSnapshot::capture(&mut player.player);
            let mut reply = action(player, package)?;
            let messages = before.after(&mut player.player);
            if !messages.is_empty() {
                let mut body: Value = serde_json::from_slice(&reply.bytes)
                    .map_err(|err| ShardError::internal(err.to_string()))?;
                body["pushMessage"] = Value::Array(messages);
                reply.bytes = serde_json::to_vec(&body)
                    .map_err(|err| ShardError::internal(err.to_string()))?
                    .into();
            }
            Ok(reply)
        })
    }

    pub(super) fn refresh_tower_push(
        &mut self, uid: &str, now: i64,
    ) -> Result<Option<Bytes>, ShardError> {
        if self.resources.package.is_none() {
            return Ok(None);
        }
        let reply = self.commit_user_request_checked(uid, now, OP_TOWER, |player, package| {
            let before = dtnext_rules::tower::UnlockSnapshot::capture(&mut player.player);
            dtnext_rules::tower_refresh_period(&mut player.player, package, now)?;
            let messages = before.after(&mut player.player);
            Self::tower_bytes(if messages.is_empty() { Vec::new() } else {
                serde_json::to_vec(&messages).map_err(|err| ShardError::internal(err.to_string()))?
            })
        })?;
        Ok((!reply.bytes.is_empty()).then_some(reply.bytes))
    }

    fn tower_seed_for(&mut self, uid: &str, now: i64, tag: &str) -> u64 {
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq = self.synthesis_seq.wrapping_add(1);
                self.synthesis_seq
            }
        };
        dtnext_rules::tower_seed(uid, seq, now, tag)
    }
}

fn tower_slots(value: &Value) -> Result<Vec<dtnext_rules::TowerSlot>, ShardError> {
    let slots = value
        .as_array()
        .ok_or_else(|| RuleError::bad_request("slots 必须是数组"))?;
    slots
        .iter()
        .map(|value| {
            let slot = dtnext_rules::quest::parse_squad_slot(value)?;
            Ok(dtnext_rules::TowerSlot {
                char_inst_id: slot.char_inst_id,
                skill_index: value.get("skillIndex").map(|_| slot.skill_index),
                current_equip: slot.current_equip,
                current_tmpl: slot.current_tmpl,
                tmpl: slot.tmpl,
            })
        })
        .collect()
}
