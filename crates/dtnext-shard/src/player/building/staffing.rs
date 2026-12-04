//! 进驻、休息、副手与换班预设。

use super::PlayerWorker;
use dtnext_rules::building_report::{assist_report_favor_snapshot, assist_report_record_assist_change};
use crate::{anyhow_to_shard, business_error, ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_rules::RuleError;

impl PlayerWorker {
    /// 模块 #2：/building/assignChar —— 派驻干员，响应 {playerDataDelta}。
    pub(crate) fn assign_char_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::assign_char(&mut self.player, package, now, room_slot_id, char_inst_ids)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(
                slot = room_slot_id,
                reject = ?reject,
                "assignChar rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::assign_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 批量换班，按本次实际变化人数提示。
    pub(crate) fn batch_change_work_char_response(
        &mut self,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_change_work_char(
            &mut self.player,
            package,
            now,
            room_slot_id,
            char_inst_ids,
        )?;
        tracing::info!(
            auto = outcome.auto,
            changed = outcome.changed_count,
            slots = ?outcome.changed_slots,
            "batchChangeWorkChar applied"
        );
        let push = crate::building::batch_push("buildingBatchChangeWorkChar", outcome.changed_count);
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_change_work_char_body(part.as_bytes(), push.as_deref())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/batchRestChar —— 清岗 + 自动补宿舍，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn batch_rest_char_response(
        &mut self,
        now: i64,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_rest_char(&mut self.player, package, now, char_inst_ids)?;
        tracing::info!(
            removed = outcome.removed,
            filled = outcome.filled,
            changed = outcome.changed,
            "batchRestChar applied"
        );
        let push = crate::building::batch_push("buildingBatchRestChar", outcome.removed + outcome.filled);
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_rest_char_body(part.as_bytes(), push.as_deref())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/useOnePresetQueue —— 应用推荐预设队列，响应 {playerDataDelta}（HTTP 202）。
    pub(crate) fn use_one_preset_queue_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::room::use_one_preset_queue_at(
            &mut self.player,
            package,
            now,
            room_slot_id,
            index,
        )?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            chars = ?outcome.char_inst_ids,
            "useOnePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_one_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/addPresetQueue —— 追加预设队列，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn add_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        char_inst_ids: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::add_preset_queue(&mut self.player, room_slot_id, char_inst_ids)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "addPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::add_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deletePresetQueue —— 按下标删除，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn delete_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::delete_preset_queue(&mut self.player, room_slot_id, index)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "deletePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delete_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editPresetQueue —— 覆盖指定下标，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn edit_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
        queue: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::edit_preset_queue(&mut self.player, room_slot_id, index, queue)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "editPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setBuildingAssist —— 未知实例按参考实现回 400（CHAR_INST_NOT_FOUND）。
    pub(crate) fn set_building_assist_response(
        &mut self,
        package: Option<&Package>,
        constants: &dtnext_rules::BuildingConstants,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let before = assist_report_favor_snapshot(&mut self.player);
        let outcome = dtnext_rules::settings::set_building_assist_at(
            &mut self.player,
            package,
            constants,
            now,
            slot_type,
            char_inst_id,
        )
        .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(slot = slot_type, inst = char_inst_id, reject = ?reject, "setBuildingAssist rejected");
            return Err(business_error(errors::CHAR_INST_NOT_FOUND));
        }
        if let Some(at) = outcome.settled_at {
            assist_report_record_assist_change(&mut self.player, at, &before);
        }
        tracing::info!(
            slot = slot_type,
            inst = char_inst_id,
            changed = outcome.changed,
            "setBuildingAssist applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_building_assist_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changePresetName。
    pub(crate) fn change_preset_name_response(
        &mut self,
        slot_id: Option<&str>,
        name: Option<&str>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_preset_name(&mut self.player, slot_id, name)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            name = outcome.name,
            applied = outcome.applied,
            "changePresetName"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_preset_name_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editLockQueue。
    pub(crate) fn edit_lock_queue_response(
        &mut self,
        lock_pos: Option<&serde_json::Value>,
        slot_id: Option<&str>,
        locked: Option<bool>,
    ) -> ShardResult {
        let outcome = dtnext_rules::edit_lock_queue(&mut self.player, lock_pos, slot_id, locked)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            updated = outcome.updated,
            "editLockQueue"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_lock_queue_body(part.as_bytes())),
            gzip: false,
        })
    }
}
