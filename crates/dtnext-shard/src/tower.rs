use super::*;
use persist::OP_TOWER;
use serde_json::{to_vec, Value};

impl PlayerWorker {
    fn tower_reply(&mut self, applied: bool) -> ShardReply {
        let mut bytes = Vec::with_capacity(128);
        if applied {
            bytes.extend_from_slice(br#"{"playerDataDelta":{"#);
        } else {
            bytes.extend_from_slice(br#"{"result":1,"playerDataDelta":{"#);
        }
        self.player.write_delta_fields(&mut bytes, &[]);
        bytes.extend_from_slice(b"}}");
        ShardReply::plain(bytes)
    }
}

impl ShardWorker {
    pub(super) fn tower_create_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: &str,
        is_hard: bool,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let applied = dtnext_rules::create_game(&mut player.player, package, tower, is_hard, now)?;
            tracing::info!(tower, is_hard, applied, "towerCreateGame");
            Ok(player.tower_reply(applied))
        })
    }

    pub(super) fn tower_init_god_card(
        &mut self,
        uid: &str,
        now: i64,
        god_card_id: &str,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::init_god_card(&mut player.player, package, god_card_id, now)?;
            tracing::info!(god_card_id, "towerInitGodCard");
            Ok(player.tower_reply(true))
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
            dtnext_rules::init_game(&mut player.player, package, strategy, tactical, now)?;
            tracing::info!(strategy, "towerInitGame");
            Ok(player.tower_reply(true))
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
            )?;
            tracing::info!(
                slots = slots.len(),
                assist = resolved_assists.len(),
                applied,
                "towerInitCard"
            );
            Ok(player.tower_reply(applied))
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
            dtnext_rules::battle_start(&mut player.player, package, stage_id, &battle_id, now)?;
            tracing::info!(stage_id, "towerBattleStart");
            Ok(ShardReply::plain(response::tower_battle_start_body(
                0,
                &to_vec(&battle_id)?,
                0,
                0,
                false,
                false,
                player.take_delta_part().as_bytes(),
                None,
            )))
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
            )?;
            tracing::info!(
                passed = outcome.passed,
                decrypt_failed = outcome.decrypt_failed,
                "towerBattleFinish"
            );
            Ok(ShardReply::plain(response::tower_battle_finish_body(
                &to_vec(&outcome.drop)?,
                outcome.is_new_record,
                &to_vec(&outcome.trap)?,
                &to_vec(&outcome.reward)?,
                b"[]",
                b"\"\"",
                player.take_delta_part().as_bytes(),
                None,
            )))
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
            )?;
            tracing::info!(group_id, char_id, give_up, "towerRecruit");
            Ok(player.tower_reply(true))
        })
    }

    pub(super) fn tower_choose_sub_god_card(
        &mut self,
        uid: &str,
        now: i64,
        sub_god_card_id: &str,
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::choose_sub_god_card(&mut player.player, package, sub_god_card_id, now)?;
            tracing::info!(sub_god_card_id, "towerChooseSubGodCard");
            Ok(player.tower_reply(true))
        })
    }

    pub(super) fn tower_settle_game(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let outcome = dtnext_rules::settle_game(&mut player.player, package, now)?;
            tracing::info!(
                cleared_layers = outcome.cleared_layers,
                granted = outcome.granted.len(),
                "towerSettleGame"
            );
            Ok(ShardReply::plain(response::tower_settle_game_body(now, player.take_delta_part().as_bytes(), None)))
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
            let items = dtnext_rules::layer_reward(&mut player.player, package, tower, Some(layers), now)?;
            tracing::info!(
                layers = ?layers.as_array().map(Vec::len),
                items = items.len(),
                "towerLayerReward"
            );
            player.json_delta_reply(&items, |items, delta| {
                response::tower_layer_reward_body(items, delta, None)
            })
        })
    }

    pub(super) fn tower_season_mission_award(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
    ) -> ShardResult {
        self.commit_tower_request(uid, now, |player, package| {
            let items = dtnext_rules::season_mission_award(&mut player.player, package, mission_ids, now)?;
            tracing::info!(
                mission_ids = mission_ids.len(),
                items = items.len(),
                "towerSeasonMissionAward"
            );
            player.json_delta_reply(&items, |items, delta| {
                response::tower_season_missons_award_body(items, delta, None)
            })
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
            let Some(outcome) = dtnext_rules::sweep_game(
                &mut player.player,
                package,
                tower,
                is_hard,
                item_id,
                inst_ids,
                now,
            )? else {
                tracing::info!(ok = false, ?tower, "towerSweepGame");
                return Ok(player.tower_reply(false));
            };
            tracing::info!(ok = true, tower = %outcome.tower, "towerSweepGame");
            Ok(ShardReply::plain(response::tower_sweep_game_body(
                &to_vec(&outcome.reward)?,
                now,
                &to_vec(&outcome.tower)?,
                outcome.is_hard,
                outcome.best,
                player.take_delta_part().as_bytes(),
                None,
            )))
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
                reply.bytes = crate::response_push::attach(&reply.bytes, messages, false)?.into();
            }
            Ok(reply)
        })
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
            let slot = dtnext_rules::parse_squad_slot(value)?;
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
