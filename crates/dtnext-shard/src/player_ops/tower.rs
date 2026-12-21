use crate::*;
use persist::OP_TOWER;
use serde_json::{to_vec, Value};

player_operation! { |worker, uid, now|
    TowerCreateGame { tower: String, is_hard: bool } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            let applied = dtnext_rules::create_game(&mut player.player, package, &tower, is_hard, now)?;
            operation_info!("tower", tower, is_hard, applied, "towerCreateGame");
            Ok(player.tower_reply(applied))
        })
    }
    TowerInitGodCard { god_card_id: String } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::init_god_card(&mut player.player, package, &god_card_id, now)?;
            operation_info!("tower", god_card_id, "towerInitGodCard");
            Ok(player.tower_reply(true))
        })
    }
    TowerInitGame { strategy: String, tactical: serde_json::Value } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::init_game(&mut player.player, package, &strategy, &tactical, now)?;
            operation_info!("tower", strategy, "towerInitGame");
            Ok(player.tower_reply(true))
        })
    }
    TowerInitCard {
        slots: serde_json::Value,
        assist: serde_json::Value,
        resolved_assists: Vec<serde_json::Value>,
    } [Ordinary] => {
        let slots = tower_slots(&slots)?;
        worker.commit_tower_request(uid, now, |player, package| {
            let applied = dtnext_rules::init_card(
                &mut player.player, package, &slots, &assist, &resolved_assists, now,
            )?;
            operation_info!("tower",
                slots = slots.len(), assist = resolved_assists.len(), applied, "towerInitCard",
            );
            Ok(player.tower_reply(applied))
        })
    }
    TowerBattleStart { stage_id: String } [Ordinary] => {
        let seed = worker.tower_seed_for(uid, now, "battleStart");
        let battle_id = training_battle_id(now, &format!("{uid}:tower:{seed}"));
        worker.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::battle_start(&mut player.player, package, &stage_id, &battle_id, now)?;
            operation_info!("tower", stage_id, "towerBattleStart");
            Ok(ShardReply::plain(response::tower_battle_start_body(
                0, &to_vec(&battle_id)?, 0, 0, false, false, player.take_delta_part().as_bytes(), None,
            )))
        })
    }
    TowerBattleFinish { data: String } [Ordinary] => {
        let seed = worker.tower_seed_for(uid, now, "battleFinish");
        worker.commit_tower_request(uid, now, |player, package| {
            let login_time = dtnext_rules::login_time_of(&mut player.player);
            let outcome = dtnext_rules::battle_finish(
                &mut player.player, package, login_time, &data, seed, now,
            )?;
            operation_info!("tower",
                passed = outcome.passed, decrypt_failed = outcome.decrypt_failed, "towerBattleFinish",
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
    TowerRecruit { group_id: String, char_id: String, give_up: bool } [Ordinary] => {
        let seed = worker.tower_seed_for(uid, now, "recruit");
        worker.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::recruit(&mut player.player, package, &group_id, &char_id, give_up, now, seed)?;
            operation_info!("tower", group_id, char_id, give_up, "towerRecruit");
            Ok(player.tower_reply(true))
        })
    }
    TowerChooseSubGodCard { sub_god_card_id: String } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            dtnext_rules::choose_sub_god_card(&mut player.player, package, &sub_god_card_id, now)?;
            operation_info!("tower", sub_god_card_id, "towerChooseSubGodCard");
            Ok(player.tower_reply(true))
        })
    }
    TowerSettleGame {} [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            let outcome = dtnext_rules::settle_game(&mut player.player, package, now)?;
            operation_info!("tower",
                cleared_layers = outcome.cleared_layers,
                granted = outcome.granted.len(),
                "towerSettleGame"
            );
            Ok(ShardReply::plain(response::tower_settle_game_body(now, player.take_delta_part().as_bytes(), None)))
        })
    }
    TowerLayerReward { tower: Option<String>, layers: serde_json::Value } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            let items = dtnext_rules::layer_reward(&mut player.player, package, tower.as_deref(), Some(&layers), now)?;
            operation_info!("tower",
                layers = ?layers.as_array().map(Vec::len), items = items.len(), "towerLayerReward",
            );
            player.json_delta_reply(&items, |items, delta| {
                response::tower_layer_reward_body(items, delta, None)
            })
        })
    }
    TowerSeasonMissionAward { mission_ids: Vec<String> } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            let items = dtnext_rules::season_mission_award(&mut player.player, package, &mission_ids, now)?;
            operation_info!("tower",
                mission_ids = mission_ids.len(), items = items.len(), "towerSeasonMissionAward",
            );
            player.json_delta_reply(&items, |items, delta| {
                response::tower_season_missons_award_body(items, delta, None)
            })
        })
    }
    TowerSweepGame {
        tower: Option<String>,
        is_hard: Option<bool>,
        item_id: Option<String>,
        inst_ids: Vec<i64>,
    } [Ordinary] => {
        worker.commit_tower_request(uid, now, |player, package| {
            let Some(outcome) = dtnext_rules::sweep_game(
                &mut player.player,
                package,
                tower.as_deref(),
                is_hard,
                item_id.as_deref(),
                &inst_ids,
                now,
            )? else {
                operation_info!("tower", ok = false, ?tower, "towerSweepGame");
                return Ok(player.tower_reply(false));
            };
            operation_info!("tower", ok = true, tower = %outcome.tower, "towerSweepGame");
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
}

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
