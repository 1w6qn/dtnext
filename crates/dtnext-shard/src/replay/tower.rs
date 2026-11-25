//! 保全派驻 WAL 重放。

use super::record_payload;
use crate::persist::{
    Record, OP_TOWER_BATTLE_FINISH, OP_TOWER_BATTLE_START, OP_TOWER_CHOOSE_SUB_GOD_CARD,
    OP_TOWER_CREATE_GAME, OP_TOWER_INIT_CARD, OP_TOWER_INIT_GAME, OP_TOWER_INIT_GOD_CARD,
    OP_TOWER_LAYER_REWARD, OP_TOWER_RECRUIT, OP_TOWER_SEASON_MISSION_AWARD, OP_TOWER_SETTLE_GAME,
    OP_TOWER_SWEEP_GAME,
};
use crate::tower::tower_slots;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use std::sync::Arc;

pub(super) fn apply(package: Option<&Arc<Package>>, state: &mut PlayerState, record: &Record) {
    match record.op {
        OP_TOWER_CREATE_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let tower = payload
                .get("tower")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let is_hard = payload
                .get("isHard")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Err(err) = dtnext_rules::create_game(
                state,
                package.map(|value| &**value),
                tower,
                is_hard,
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower createGame failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_GOD_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let god_card_id = payload
                .get("godCardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::init_god_card(state, package.map(|value| &**value), god_card_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initGodCard failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let strategy = payload
                .get("strategy")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let tactical = payload
                .get("tactical")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Err(err) =
                dtnext_rules::init_game(state, package.map(|value| &**value), strategy, &tactical)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initGame failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            if payload
                .get("towerVersion")
                .and_then(serde_json::Value::as_i64)
                != Some(2)
            {
                return;
            }
            let slots = tower_slots(&payload["slots"]);
            let assist = payload
                .get("assist")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            if let Err(err) =
                dtnext_rules::init_card(state, package.map(|value| &**value), &slots, &assist)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initCard failed; skipping"
                );
            }
        }
        OP_TOWER_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let battle_id = payload
                .get("battleId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::battle_start(state, stage_id, battle_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower battleStart failed; skipping"
                );
            }
        }
        OP_TOWER_BATTLE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let complete_state = payload
                .get("completeState")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let trap: Vec<(String, String)> = payload
                .get("trap")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            let pair = entry.as_array()?;
                            Some((
                                pair.first()?.as_str()?.to_string(),
                                pair.get(1)?.as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let seed = payload
                .get("seed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::battle_finish_replay(
                state,
                package.map(|value| &**value),
                complete_state,
                &trap,
                seed,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower battleFinish failed; skipping"
                );
            }
        }
        OP_TOWER_RECRUIT => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_id = payload
                .get("charId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let give_up = payload
                .get("giveUp")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let seed = payload
                .get("seed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::recruit(
                state,
                package.map(|value| &**value),
                char_id,
                give_up,
                record.ts,
                seed,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower recruit failed; skipping"
                );
            }
        }
        OP_TOWER_CHOOSE_SUB_GOD_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let sub_god_card_id = payload
                .get("subGodCardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::choose_sub_god_card(
                state,
                package.map(|value| &**value),
                sub_god_card_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower chooseSubGodCard failed; skipping"
                );
            }
        }
        OP_TOWER_SETTLE_GAME => {
            if let Err(err) =
                dtnext_rules::settle_game(state, package.map(|value| &**value), record.ts)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower settleGame failed; skipping"
                );
            }
        }
        OP_TOWER_LAYER_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let tower = payload.get("tower").and_then(serde_json::Value::as_str);
            let layers = payload
                .get("layers")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            if let Err(err) = dtnext_rules::layer_reward(
                state,
                package.map(|value| &**value),
                tower,
                Some(&layers),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower layerReward failed; skipping"
                );
            }
        }
        OP_TOWER_SEASON_MISSION_AWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let mission_ids: Vec<String> = payload
                .get("missionIds")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::season_mission_award(
                state,
                package.map(|value| &**value),
                Some(&mission_ids),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower seasonMissionAward failed; skipping"
                );
            }
        }
        OP_TOWER_SWEEP_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            if payload
                .get("towerVersion")
                .and_then(serde_json::Value::as_i64)
                != Some(2)
            {
                return;
            }
            let tower = payload.get("tower").and_then(serde_json::Value::as_str);
            let is_hard = payload.get("isHard").and_then(serde_json::Value::as_bool);
            let item_id = payload.get("itemId").and_then(serde_json::Value::as_str);
            let inst_ids: Vec<i64> = payload
                .get("instIds")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.iter().filter_map(serde_json::Value::as_i64).collect())
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::sweep_game(
                state,
                package.map(|value| &**value),
                tower,
                is_hard,
                item_id,
                &inst_ids,
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower sweepGame failed; skipping"
                );
            }
        }
        _ => unreachable!("tower op guard rejected non-tower record"),
    }
}
