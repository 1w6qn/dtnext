//! 基建 WAL 的时钟、生产、排班、房间与家具操作。

use super::{record_payload, Context, PendingFormat};
use crate::building::timed::{Kind, TimedAction};
use crate::building::{is_stationed_instance, tick_elapsed, BuildingTickResources};
use crate::persist::*;
use crate::{parse_recycle_cost_items, ClueOp, PlayerWorker, ShardError};
use dtnext_data::Package;
use dtnext_rules::{ClueConstants, RuleError};
use dtnext_state::PlayerState;
use dtnext_store::wal::Record;
use serde_json::Value;
use std::{borrow::Cow, sync::Arc};

pub(super) fn pending_format(op: u16) -> Option<PendingFormat> {
    let version = match op {
        OP_CHANGE_DIY_SOLUTION | OP_UPGRADE_ROOM => 3,
        OP_SET_PRIVATE_DORM_OWNER | OP_WORKSHOP_DECOMPOSITION => 2,
        _ if Kind::from_op(op).is_some() => 3,
        _ => return None,
    };
    Some(PendingFormat::JsonVersion("version", version))
}

pub(super) fn apply(context: &Context<'_>, state: &mut PlayerState, record: &Record) -> bool {
    match record.op {
        OP_BUILDING_ELAPSED_RECYCLE => context.replay_elapsed(state, record),
        OP_SETTLE_RECYCLE_ROOM | OP_BOOST_RECYCLE_ROOM => context.recycle(state, record),
        OP_WORKSHOP_SYNTHESIS => context.workshop_synthesis(state, record),
        OP_ASSIGN_CHAR => context.assign_char(state, record),
        OP_BATCH_CHANGE_WORK_CHAR => context.batch_change_work_char(state, record),
        OP_BATCH_REST_CHAR => context.batch_rest_char(state, record),
        OP_USE_ONE_PRESET_QUEUE => context.use_one_preset_queue(state, record),
        OP_ADD_PRESET_QUEUE => context.add_preset_queue(state, record),
        OP_DELETE_PRESET_QUEUE => context.delete_preset_queue(state, record),
        OP_CHANGE_BGM => context.change_bgm(state, record),
        OP_SET_BUILDING_ASSIST => context.set_building_assist(state, record),
        OP_BUY_LABOR => context.buy_labor(state, record),
        OP_SET_PRIVATE_DORM_OWNER => context.set_private_dorm_owner(state, record),
        OP_CLEAR_CONSTRUCTION_SLOT => context.clear_construction_slot(state, record),
        OP_CLUE => context.clue(state, record),
        OP_GAIN_INTIMACY => context.gain_intimacy(state, record),
        OP_GAIN_ALL_INTIMACY => context.gain_all_intimacy(state, record),
        OP_GAIN_ASSIST_INTIMACY => context.gain_assist_intimacy(state, record),
        OP_CONFIRM_PRIVATE_DORM_INTIMACY => context.confirm_private_dorm_intimacy(state, record),
        OP_UPGRADE_DIY_LEVEL => context.upgrade_diy_level(state, record),
        OP_WORKSHOP_DECOMPOSITION => context.workshop_decomposition(state, record),
        OP_CHANGE_PRESET_NAME => context.change_preset_name(state, record),
        OP_SAVE_DIY_PRESET_SOLUTION => context.save_diy_preset_solution(state, record),
        OP_CHANGE_DIY_SOLUTION => context.change_diy_solution(state, record),
        OP_EDIT_LOCK_QUEUE => context.edit_lock_queue(state, record),
        OP_UPGRADE_SPECIALIZATION => context.upgrade_specialization(state, record),
        OP_COMPLETE_UPGRADE_SPECIALIZATION => {
            context.complete_upgrade_specialization(state, record)
        }
        OP_VISIT_BUILDING => context.visit_building(state, record),
        OP_EDIT_PRESET_QUEUE => context.edit_preset_queue(state, record),
        OP_BUILD_ROOM => context.build_room(state, record),
        OP_UPGRADE_ROOM => context.upgrade_room(state, record),
        OP_COMPLETE_UPGRADE_ROOM => context.complete_upgrade_room(state, record),
        OP_DEGRADE_ROOM => context.degrade_room(state, record),
        op => match Kind::from_op(op) {
            Some(kind) => context.replay_timed(state, record, kind),
            None => return false,
        },
    }
    true
}

impl Context<'_> {
    fn tick_resources(&self) -> BuildingTickResources<'_> {
        BuildingTickResources {
            formulas: &self.resources.manufact_formulas,
            constants: &self.resources.building_constants,
            trading: &self.resources.trading,
            clue: &self.resources.clue,
            package: self.resources.package.as_deref(),
        }
    }

    fn replay_elapsed(&self, state: &mut PlayerState, record: &Record) {
        let version = match record.payload.as_slice() {
            [version] => *version,
            _ => 0,
        };
        let mut prepared = state.fork();
        match tick_elapsed(&mut prepared, self.tick_resources(), record.ts, version) {
            Ok(true) => *state = prepared,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay building elapsed failed")
            }
        }
    }

    /// 基建时钟与业务操作在同一候选态完成，调用方仅在业务成功后发布。
    pub(super) fn prepare_building_skill_scope(
        &self,
        state: &PlayerState,
        record: &Record,
        payload: &Value,
    ) -> Option<PlayerState> {
        use dtnext_rules::building_timeline;

        let mut candidate = state.fork();
        let version = match payload
            .get("buildingSkillScopeVersion")
            .and_then(Value::as_i64)
        {
            Some(1) => building_timeline::BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE,
            Some(2) => building_timeline::BUILDING_ELAPSED_CONTROL_FACTION_ROSTER,
            Some(3) => building_timeline::BUILDING_ELAPSED_SKILL_DATA_FIXES,
            Some(4) => building_timeline::CURRENT_VERSION,
            _ => return Some(candidate),
        };
        let inst = payload
            .get("buildingSkillScopeInstId")
            .and_then(Value::as_i64);
        if self.resources.package.is_some()
            && inst.is_none_or(|inst| is_stationed_instance(&mut candidate, inst))
        {
            if let Err(err) =
                tick_elapsed(&mut candidate, self.tick_resources(), record.ts, version)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay building skill scope initialization failed");
                return None;
            }
        }
        Some(candidate)
    }

    fn replay_timed(&self, state: &mut PlayerState, record: &Record, kind: Kind) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let mut staged = PlayerWorker::new(candidate, self.resources.package.clone());
        let result = decode_timed(kind, &payload)
            .and_then(|action| action.apply(&mut staged, record.ts, self.resources));
        match result {
            Ok(_) => *state = staged.player,
            Err(error) => {
                tracing::warn!(seq = record.seq, uid = %record.uid, ?error, "replay timed building action failed")
            }
        }
    }

    fn recycle(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let result = match package {
            Some(package) => replay_recycle_record(record, state, package),
            None => Err(RuleError::internal("回收站重放需要内容包")),
        };
        if let Err(error) = result {
            tracing::warn!(seq = record.seq, uid = %record.uid, %error, "replay recycle room failed; skipping");
        }
    }

    fn workshop_synthesis(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let workshop_formulas = &self.resources.workshop_formulas;
        let workshop_bonus = &self.resources.workshop_bonus;
        let item_catalog = &self.resources.item_catalog;
        let char_names = &self.resources.char_names;
        let Some(package) = package else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay workshopSynthesis without a content package; skipping"
            );
            return;
        };
        let Some(payload) = record_payload(record) else {
            return;
        };
        let formula_id = payload
            .get("formulaId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let times = payload
            .get("times")
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        let version = payload
            .get("version")
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        // 随机结果必须与实时执行逐字一致：种子只由 (uid, seq, ts, formulaId, times) 决定。
        let seed =
            dtnext_rules::synthesis_seed(&record.uid, record.seq, record.ts, formula_id, times);
        let mut rng = dtnext_rules::SeededRng::new(seed);
        let old_bonus = (version < 5)
            .then(|| dtnext_rules::workshop_synth::load_workshop_bonus_legacy(package.as_ref()));
        let timed = version >= 2;
        let mut prepared = timed.then(|| state.fork());
        match crate::building::apply_workshop(
            prepared.as_mut().unwrap_or(state),
            workshop_formulas,
            old_bonus.as_ref().unwrap_or(workshop_bonus),
            item_catalog,
            char_names,
            package.as_ref(),
            record.ts,
            formula_id,
            times,
            &mut rng,
            version,
        ) {
            Ok(_) => {
                if let Some(prepared) = prepared {
                    *state = prepared;
                }
            }
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay workshopSynthesis failed; skipping (original request did not apply)"
            ),
        }
    }

    fn assign_char(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        if room_slot_id.is_empty() {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay assignChar skipped: missing roomSlotId"
            );
            return;
        }
        let char_inst_ids: Vec<i64> = payload
            .get("charInstIdList")
            .and_then(|value| value.as_array())
            .map(|list| list.iter().filter_map(|item| item.as_i64()).collect())
            .unwrap_or_default();
        match dtnext_rules::room::replay_pre_station_validation_assign_char(
            &mut candidate,
            package.map(|pkg| pkg.as_ref()),
            record.ts,
            &room_slot_id,
            &char_inst_ids,
        ) {
            Ok(_) => *state = candidate,
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay assignChar failed; skipping (original request did not apply)"
            ),
        }
    }

    fn batch_change_work_char(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let char_inst_ids = payload
            .get("charInstIdList")
            .and_then(|value| value.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|item| item.as_i64())
                    .collect::<Vec<i64>>()
            });
        match dtnext_rules::room::replay_pre_station_validation_batch_change_work_char(
            &mut candidate,
            package.map(|pkg| pkg.as_ref()),
            record.ts,
            room_slot_id.as_deref(),
            char_inst_ids.as_deref(),
        ) {
            Ok(_) => *state = candidate,
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay batchChangeWorkChar failed; skipping (original request did not apply)"
            ),
        }
    }

    fn batch_rest_char(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let char_inst_ids = payload
            .get("charInstIdList")
            .and_then(|value| value.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|item| item.as_i64())
                    .collect::<Vec<i64>>()
            });
        match dtnext_rules::batch_rest_char(
            &mut candidate,
            package.map(|pkg| pkg.as_ref()),
            record.ts,
            char_inst_ids.as_deref(),
        ) {
            Ok(_) => *state = candidate,
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay batchRestChar failed; skipping (original request did not apply)"
            ),
        }
    }

    fn use_one_preset_queue(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay useOnePresetQueue has no slotId; skipping"
            );
            return;
        };
        // 旧 WAL 缺 index 时保留历史自动推荐行为。
        match dtnext_rules::room::replay_pre_station_validation_use_one_preset_queue_at(
            &mut candidate,
            package.map(|pkg| pkg.as_ref()),
            record.ts,
            slot_id,
            payload.get("index").and_then(serde_json::Value::as_i64),
        ) {
            Ok(_) => *state = candidate,
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay useOnePresetQueue failed; skipping (original request did not apply)"
            ),
        }
    }

    fn add_preset_queue(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay addPresetQueue has no slotId; skipping"
            );
            return;
        };
        let list: Option<Vec<i64>> = payload
            .get("charInstIdList")
            .and_then(|value| value.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_i64)
                    .collect()
            });
        match dtnext_rules::add_preset_queue(state, slot_id, list.as_deref()) {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay addPresetQueue failed; skipping (original request did not apply)"
            ),
        }
    }

    fn delete_preset_queue(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay deletePresetQueue has no slotId; skipping"
            );
            return;
        };
        let index = payload.get("index").and_then(serde_json::Value::as_i64);
        match dtnext_rules::delete_preset_queue(state, slot_id, index) {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay deletePresetQueue failed; skipping (original request did not apply)"
            ),
        }
    }

    fn change_bgm(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(music_id) = payload.get("musicId").and_then(|value| value.as_str()) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay changeBGM has no musicId; skipping"
            );
            return;
        };
        match dtnext_rules::change_bgm(state, package.map(|pkg| pkg.as_ref()), music_id) {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay changeBGM failed; skipping (original request did not apply)"
            ),
        }
    }

    fn set_building_assist(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(slot_type) = payload.get("type").and_then(serde_json::Value::as_i64) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay setBuildingAssist has no type; skipping"
            );
            return;
        };
        let Some(char_inst_id) = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64)
        else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay setBuildingAssist has no charInstId; skipping"
            );
            return;
        };
        match dtnext_rules::set_building_assist(
            state,
            package.map(|value| &**value),
            slot_type,
            char_inst_id,
        ) {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay setBuildingAssist failed; skipping (original request did not apply)"
            ),
        }
    }

    fn buy_labor(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let buy_count = payload.get("buyCount").and_then(serde_json::Value::as_i64);
        let cost_ap = payload.get("costAp").and_then(serde_json::Value::as_i64);
        let package = package.map(|value| value.as_ref());
        let result = if payload["version"].as_i64() == Some(3) {
            dtnext_rules::labor::replay_pre_ap_clock_buy_labor_at(
                &mut candidate,
                package,
                record.ts,
                buy_count,
                cost_ap,
            )
        } else {
            dtnext_rules::buy_labor(&mut candidate, package, buy_count, cost_ap)
        };
        match result {
            Ok(_) => *state = candidate,
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay buyLabor failed; skipping (original request did not apply)"
            ),
        }
    }

    fn set_private_dorm_owner(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let slot_id = payload
            .get("slotId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let char_inst_id = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64);
        if slot_id.is_empty() {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay setPrivateDormOwner skipped: missing slotId"
            );
            return;
        }
        let result = dtnext_rules::set_private_dorm_owner(state, slot_id, char_inst_id);
        match result {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay setPrivateDormOwner failed; skipping (original request did not apply)"
            ),
        }
    }

    fn clear_construction_slot(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let payload = serde_json::from_slice::<serde_json::Value>(&record.payload);
        let slot = payload
            .as_ref()
            .ok()
            .and_then(|value| value.get("roomSlotId"))
            .and_then(serde_json::Value::as_str);
        let Some(slot) = slot else {
            tracing::warn!(seq = record.seq, uid = %record.uid, "missing cleanRoomSlot payload");
            return;
        };
        match dtnext_rules::construction::clean_room_slot(
            state,
            package.map(|pkg| pkg.as_ref()),
            record.ts,
            slot,
        ) {
            Ok(None) => {}
            outcome => tracing::warn!(
                seq = record.seq, uid = %record.uid, ?outcome, "replay cleanRoomSlot did not apply"
            ),
        }
    }

    fn clue(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let clue = &self.resources.clue;
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let Some(op) = ClueOp::from_payload(&payload) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay clue has unknown op; skipping"
            );
            return;
        };
        if payload["version"].as_i64() == Some(3) {
            let mut player = PlayerWorker::new(candidate, package.cloned());
            match player.clue_response(record.ts, &op, clue) {
                Ok(_) => *state = player.player,
                Err(error) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    ?error,
                    "replay timed clue failed; skipping"
                ),
            }
            return;
        }
        if let Err(err) = replay_clue(
            &mut candidate,
            clue,
            &op,
            record.ts,
            package.map(|value| &**value),
        ) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay clue failed; skipping (original request did not apply)"
            );
        } else {
            *state = candidate;
        }
    }

    fn gain_intimacy(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let constants = &self.resources.building_constants;
        let Some(payload) = record_payload(record) else {
            return;
        };
        let current = payload.get("version").and_then(serde_json::Value::as_i64) == Some(2);
        let maximum = payload
            .get("maxFavor")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
        let Some(char_inst_id) = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64)
        else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay gainIntimacy has no charInstId; skipping"
            );
            return;
        };
        let result = if current {
            dtnext_rules::intimacy::consume_intimacy(state, char_inst_id, maximum)
        } else {
            dtnext_rules::gain_intimacy(state, constants.basic_favor_per_day, char_inst_id)
        };
        match result {
            Ok(outcome) => {
                if outcome.applied {
                    if let Some(package) = package {
                        let _ =
                            dtnext_rules::mission_on_gain_intimacy(state, package, record.ts, 1);
                    }
                }
            }
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay gainIntimacy failed; skipping (original request did not apply)"
            ),
        }
    }

    fn gain_all_intimacy(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let constants = &self.resources.building_constants;
        let versioned = if record.payload.is_empty() {
            serde_json::Value::Null
        } else {
            record_payload(record).unwrap_or(serde_json::Value::Null)
        };
        let current = versioned.get("version").and_then(serde_json::Value::as_i64) == Some(2);
        let maximum = versioned
            .get("maxFavor")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
        let result = if current {
            dtnext_rules::intimacy::consume_all_intimacy(state, maximum)
        } else {
            dtnext_rules::gain_all_intimacy(state, constants.basic_favor_per_day)
        };
        match result {
            Ok(outcome) => {
                if let Some(package) = package {
                    let _ = dtnext_rules::mission_on_gain_intimacy(
                        state,
                        package,
                        record.ts,
                        outcome
                            .normal
                            .saturating_add(outcome.assist)
                            .saturating_add(outcome.private_related),
                    );
                }
            }
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay gainAllIntimacy failed; skipping (original request did not apply)"
            ),
        }
    }

    fn gain_assist_intimacy(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let constants = &self.resources.building_constants;
        let versioned = if record.payload.is_empty() {
            serde_json::Value::Null
        } else {
            record_payload(record).unwrap_or(serde_json::Value::Null)
        };
        let maximum = versioned
            .get("maxFavor")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
        let result = match versioned.get("version").and_then(serde_json::Value::as_i64) {
            Some(3) => {
                let Some(char_inst_id) = versioned
                    .get("charInstId")
                    .and_then(serde_json::Value::as_i64)
                else {
                    tracing::warn!(seq=record.seq, uid=%record.uid, "replay gainAssistIntimacy has no charInstId; skipping");
                    return;
                };
                dtnext_rules::intimacy::consume_assist_intimacy_for(state, char_inst_id, maximum)
            }
            Some(2) => dtnext_rules::intimacy::consume_assist_intimacy(state, maximum),
            None => dtnext_rules::gain_assist_intimacy(state, constants.basic_favor_per_day),
            Some(version) => {
                tracing::warn!(seq=record.seq, uid=%record.uid, version, "unsupported gainAssistIntimacy WAL version; skipping");
                return;
            }
        };
        match result {
            Ok(outcome) => {
                if let Some(package) = package {
                    let _ = dtnext_rules::mission_on_gain_intimacy(
                        state,
                        package,
                        record.ts,
                        outcome.assist,
                    );
                }
            }
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay gainAssistIntimacy failed; skipping (original request did not apply)"
            ),
        }
    }

    fn confirm_private_dorm_intimacy(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let char_inst_id = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64);
        let max_favor = payload.get("maxFavor").and_then(serde_json::Value::as_i64);
        let (Some(char_inst_id), Some(max_favor)) = (char_inst_id, max_favor) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay confirmPrivateDormIntimacy payload incomplete; skipping"
            );
            return;
        };
        let result = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
            dtnext_rules::intimacy::consume_private_dorm_intimacy(state, char_inst_id, max_favor)
                .map(|_| ())
        } else {
            dtnext_rules::confirm_private_dorm_intimacy(state, char_inst_id, max_favor).map(|_| ())
        };
        if let Err(err) = result {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay confirmPrivateDormIntimacy failed; skipping (original request did not apply)"
            );
        }
    }

    fn upgrade_diy_level(&self, state: &mut PlayerState, record: &Record) {
        if let Err(err) = dtnext_rules::upgrade_diy_level(state, record.ts) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay upgradeDiyLevel failed; skipping (original request did not apply)"
            );
        }
    }

    fn workshop_decomposition(&self, state: &mut PlayerState, record: &Record) {
        let furniture = self.resources.furniture.as_ref();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let furni_id = payload.get("furniId").and_then(serde_json::Value::as_str);
        let times = payload.get("times").and_then(serde_json::Value::as_i64);
        let (Some(furni_id), Some(times)) = (furni_id, times) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay workshopDecomposition payload incomplete; skipping"
            );
            return;
        };
        if let Err(err) =
            dtnext_rules::furniture::decompose_furniture(state, furniture, furni_id, times)
        {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay workshopDecomposition failed; skipping (original request did not apply)"
            );
        }
    }

    fn change_preset_name(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
        let name = payload.get("name").and_then(serde_json::Value::as_str);
        if let Err(err) = dtnext_rules::change_preset_name(state, slot_id, name) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay changePresetName failed; skipping"
            );
        }
    }

    fn save_diy_preset_solution(&self, state: &mut PlayerState, record: &Record) {
        let furniture = self.resources.furniture.as_ref();
        let Some(payload) = record_payload(record) else {
            return;
        };
        if let Err(err) = dtnext_rules::save_diy_preset_solution(state, furniture, &payload) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay saveDiyPresetSolution failed; skipping"
            );
        }
    }

    fn change_diy_solution(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let furniture = self.resources.furniture.as_ref();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(mut candidate) = self.prepare_building_skill_scope(state, record, &payload)
        else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let solution = payload
            .get("solution")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let result = dtnext_rules::diy::change_diy_solution_at(
            &mut candidate,
            furniture,
            room_slot_id,
            &solution,
            package.map(|value| &**value),
            record.ts,
        );
        if let Err(err) = result {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay changeDiySolution failed; skipping"
            );
        } else {
            *state = candidate;
        }
    }

    fn edit_lock_queue(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let lock_pos = payload.get("lockPos");
        let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
        let locked = payload.get("locked").and_then(serde_json::Value::as_bool);
        if let Err(err) = dtnext_rules::edit_lock_queue(state, lock_pos, slot_id, locked) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay editLockQueue failed; skipping"
            );
        }
    }

    fn upgrade_specialization(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(package) = package else {
            return;
        };
        let char_inst_id = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64);
        let skill_index = payload
            .get("skillIndex")
            .and_then(serde_json::Value::as_i64);
        let instant = payload
            .get("instant")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let request = dtnext_rules::UpgradeRequest {
            char_inst_id,
            skill_index,
            target_level: payload
                .get("targetLevel")
                .and_then(serde_json::Value::as_i64),
        };
        if let Err(err) =
            dtnext_rules::upgrade_specialization(state, package, record.ts, &request, instant)
        {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay upgradeSpecialization failed; skipping"
            );
        }
    }

    fn complete_upgrade_specialization(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let char_inst_id = payload
            .get("charInstId")
            .and_then(serde_json::Value::as_i64);
        let target_skill = payload
            .get("targetSkill")
            .and_then(serde_json::Value::as_i64);
        let Some(package) = package else {
            return;
        };
        if let Err(err) = dtnext_rules::complete_upgrade_specialization(
            state,
            &**package,
            record.ts,
            char_inst_id,
            target_skill,
        ) {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay completeUpgradeSpecialization failed; skipping"
            );
        }
    }

    fn visit_building(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(friend_id) = payload.get("friendId").and_then(serde_json::Value::as_str) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay visitBuilding has no friendId; skipping"
            );
            return;
        };
        if let Err(err) =
            dtnext_rules::visit_building(state, package.map(|value| &**value), record.ts, friend_id)
        {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay visitBuilding failed; skipping (original request did not apply)"
            );
        }
    }

    fn edit_preset_queue(&self, state: &mut PlayerState, record: &Record) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay editPresetQueue has no slotId; skipping"
            );
            return;
        };
        let index = payload.get("index").and_then(serde_json::Value::as_i64);
        let queue: Option<Vec<i64>> =
            payload
                .get("queue")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(serde_json::Value::as_i64)
                        .collect()
                });
        match dtnext_rules::edit_preset_queue(state, slot_id, index, queue.as_deref()) {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay editPresetQueue failed; skipping (original request did not apply)"
            ),
        }
    }

    fn build_room(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let room_id = payload
            .get("roomId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        if room_slot_id.is_empty() || room_id.is_empty() {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay buildRoom skipped: missing roomSlotId/roomId"
            );
            return;
        }
        let package = package.map(|pkg| pkg.as_ref());
        let change = |state: &mut PlayerState| {
            dtnext_rules::construction::replay_pre_lifecycle_build_room(
                state,
                package,
                room_slot_id,
                room_id,
                record.ts,
            )
        };
        let result = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
            dtnext_rules::construction::apply_timed_change(
                state,
                package,
                record.ts,
                change,
                |outcome| outcome.built,
            )
        } else {
            change(state)
        };
        match result {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay buildRoom failed; skipping (original request did not apply)"
            ),
        }
    }

    fn upgrade_room(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let target_level = payload
            .get("targetLevel")
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        if room_slot_id.is_empty() || target_level <= 0 {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay upgradeRoom skipped: missing roomSlotId/targetLevel"
            );
            return;
        }
        let package = package.map(Arc::as_ref);
        let result = dtnext_rules::construction::apply_timed_change(
            state,
            package,
            record.ts,
            |state| {
                dtnext_rules::construction::upgrade_room(
                    state,
                    package,
                    record.ts,
                    room_slot_id,
                    target_level,
                )
            },
            |outcome| outcome.upgraded,
        );
        match result {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay upgradeRoom failed; skipping (original request did not apply)"
            ),
        }
    }

    fn complete_upgrade_room(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        // 历史记录 payload 为空；新记录只完成明确指定且已到期的房间。
        let result = if record.payload.is_empty() {
            dtnext_rules::complete_upgrade_room(state, package.map(|pkg| pkg.as_ref()), record.ts)
        } else {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let (Some(version @ (2 | 3)), Some(slot), Some(level)) = (
                payload.get("version").and_then(serde_json::Value::as_i64),
                payload
                    .get("roomSlotId")
                    .and_then(serde_json::Value::as_str),
                payload
                    .get("targetLevel")
                    .and_then(serde_json::Value::as_i64),
            ) else {
                tracing::warn!(seq=record.seq, uid=%record.uid, "invalid completeUpgradeRoom payload; skipping");
                return;
            };
            let package = package.map(|pkg| pkg.as_ref());
            let change = |state: &mut PlayerState| {
                dtnext_rules::construction::complete_upgrade_room_targeted(
                    state, package, slot, level, record.ts,
                )
            };
            if version == 3 {
                dtnext_rules::construction::apply_timed_change(
                    state,
                    package,
                    record.ts,
                    change,
                    |outcome| !outcome.completed.is_empty(),
                )
            } else {
                change(state)
            }
        };
        match result {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay completeUpgradeRoom failed; skipping"
            ),
        }
    }

    fn degrade_room(&self, state: &mut PlayerState, record: &Record) {
        let package = self.package();
        let Some(payload) = record_payload(record) else {
            return;
        };
        let room_slot_id = payload
            .get("roomSlotId")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        if room_slot_id.is_empty() {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                "replay degradeRoom skipped: missing roomSlotId"
            );
            return;
        }
        let package = package.map(|pkg| pkg.as_ref());
        let change =
            |state: &mut PlayerState| dtnext_rules::degrade_room(state, package, room_slot_id);
        let result = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
            dtnext_rules::construction::apply_timed_change(
                state,
                package,
                record.ts,
                change,
                |outcome| outcome.degraded,
            )
        } else {
            change(state)
        };
        match result {
            Ok(_) => {}
            Err(err) => tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay degradeRoom failed; skipping (original request did not apply)"
            ),
        }
    }
}

fn decode_timed(kind: Kind, payload: &Value) -> Result<TimedAction<'_>, ShardError> {
    // 旧有 v3 的解码容错是协议的一部分，列表过滤、字段默认值和必填字段各自保留。
    let slots = |key: &str| {
        Cow::Owned(
            payload[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect(),
        )
    };
    let missing = |key: &str| ShardError::from(RuleError::bad_request(format!("缺少 {key}")));
    let required_text = |key: &str| payload[key].as_str().ok_or_else(|| missing(key));
    Ok(match kind {
        Kind::SettleManufacture => TimedAction::SettleManufacture {
            room_slot_ids: slots("roomSlotIdList"),
            supplement: payload["supplement"].as_i64().unwrap_or_default(),
        },
        Kind::ChangeManufactureSolution => TimedAction::ChangeManufactureSolution {
            room_slot_id: payload["roomSlotId"].as_str().unwrap_or_default(),
            target_formula_id: payload["targetFormulaId"].as_str().unwrap_or_default(),
            solution_count: payload["solutionCount"].as_i64().unwrap_or_default(),
        },
        Kind::SettleSale => TimedAction::SettleSale {
            room_slot_ids: slots("roomSlotIdList"),
        },
        Kind::DeliveryOrder => TimedAction::DeliveryOrder {
            slot_id: required_text("slotId")?,
            order_id: payload["orderId"].as_i64(),
        },
        Kind::DeliveryBatchOrder => TimedAction::DeliveryBatchOrder {
            slot_list: slots("slotList"),
        },
        Kind::AccelerateOrder => TimedAction::AccelerateOrder {
            slot_id: required_text("slotId")?,
            order_id: payload["orderId"].as_i64(),
            cost: payload["cost"].as_i64(),
        },
        Kind::ChangeStrategy => TimedAction::ChangeStrategy {
            slot_id: required_text("slotId")?,
            strategy: required_text("strategy")?,
        },
        Kind::ChangeSaleSolution => TimedAction::ChangeSaleSolution {
            slot_id: required_text("slotId")?,
            strategy: payload["targetFormulaId"].as_str(),
            stock_limit: payload["solutionCount"].as_i64(),
        },
        Kind::DeleteOrder => TimedAction::DeleteOrder {
            slot_id: required_text("slotId")?,
            order_id: payload["orderId"]
                .as_i64()
                .ok_or_else(|| missing("orderId"))?,
        },
        Kind::AccelerateSolution => TimedAction::AccelerateSolution {
            slot_id: required_text("slotId")?,
            cost: payload["cost"].as_i64(),
        },
    })
}

fn replay_recycle_record(
    record: &Record,
    state: &mut PlayerState,
    package: &Package,
) -> Result<(), RuleError> {
    use dtnext_contract::request::{BuildingBoostRecycleRequest, BuildingSettleRecycleRequest};

    let mut prepared = state.fork();
    match record.op {
        OP_SETTLE_RECYCLE_ROOM => {
            let req = BuildingSettleRecycleRequest::parse(&record.payload)
                .map_err(|err| RuleError::bad_request(err.to_string()))?;
            dtnext_rules::recycle::settle(
                &mut prepared,
                package,
                record.ts,
                &req.room_slot_id_list,
            )?;
        }
        OP_BOOST_RECYCLE_ROOM => {
            let req = BuildingBoostRecycleRequest::parse(&record.payload)
                .map_err(|err| RuleError::bad_request(err.to_string()))?;
            let costs = parse_recycle_cost_items(&req.cost_item_list)
                .ok_or_else(|| RuleError::bad_request("无效的 costItemList"))?;
            dtnext_rules::recycle::boost(
                &mut prepared,
                package,
                record.ts,
                &req.room_slot_id,
                &costs,
            )?;
        }
        _ => unreachable!("not a recycle room WAL operation"),
    }
    *state = prepared;
    Ok(())
}

/// 重放一条会客室/线索记录：与实时执行走同一套规则函数。
///
/// 线索 id 的随机部分由 (uid, now, 库存) 确定性推出，重放同一 now 得到同一张线索。
fn replay_clue(
    state: &mut PlayerState,
    clue: &ClueConstants,
    op: &ClueOp,
    now: i64,
    package: Option<&Package>,
) -> Result<(), RuleError> {
    match op {
        ClueOp::Daily => {
            dtnext_rules::get_daily_clue(state, clue, now)?;
        }
        ClueOp::Send { clue_id, friend_id } => {
            dtnext_rules::send_clue(state, clue, package, clue_id, friend_id, now)?;
        }
        ClueOp::SendAuto => {
            dtnext_rules::send_clue_auto(state, clue, now)?;
        }
        ClueOp::Receive { clue_ids } => {
            dtnext_rules::receive_clue_to_stock(state, clue, clue_ids)?;
        }
        ClueOp::PutBoard { clue_id } => {
            dtnext_rules::put_clue_to_the_board(state, clue_id)?;
        }
        ClueOp::PutBoardAuto => {
            dtnext_rules::put_clue_to_the_board_auto(state)?;
        }
        ClueOp::TakeBoard { ty } => {
            dtnext_rules::take_clue_from_board(state, ty)?;
        }
        ClueOp::DeleteOwn { clue_id } => {
            dtnext_rules::delete_own_clue(state, clue, clue_id)?;
        }
        ClueOp::DeleteReceive { clue_id } => {
            dtnext_rules::delete_receive_clue(state, clue_id)?;
        }
        ClueOp::Box => {
            dtnext_rules::get_clue_box(state, clue, now)?;
        }
        ClueOp::MeetingReward => {
            dtnext_rules::get_meetingroom_reward(state)?;
        }
        ClueOp::BoardContent => {
            dtnext_rules::get_message_board_content(state, package, now)?;
        }
        ClueOp::ConfirmBoardReward => {
            dtnext_rules::confirm_message_board_reward(state, package, now)?;
        }
        ClueOp::StartInfoShare => {
            dtnext_rules::start_info_share(state, package, now)?;
        }
        ClueOp::InfoShareReward { friend_count } => {
            dtnext_rules::get_info_share_reward(state, package, now, *friend_count)?;
        }
    }
    Ok(())
}
