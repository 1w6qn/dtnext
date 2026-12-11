//! 设施建造、升降级、回收与宿舍归属。

use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;
use dtnext_rules::construction::{BuildReject, UpgradeReject};
use dtnext_rules::{furniture::FurnitureIndex, RuleError};

// Both native completion callbacks test only result == 0; 1 selects their labor-sync failure path.
const LABOR_SYNC_FAILED_RESULT: &[u8] = b"1";

impl PlayerWorker {
    pub(crate) fn settle_recycle_room_response(
        &mut self,
        package: &Package,
        now: i64,
        room_slot_ids: &[String],
    ) -> ShardResult {
        let rewards = dtnext_rules::recycle::settle(&mut self.player, package, now, room_slot_ids)?;
        let rewards = Self::granted_items_json(&rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_recycle_room_body(&rewards, part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn boost_recycle_room_response(
        &mut self,
        package: &Package,
        now: i64,
        room_slot_id: &str,
        costs: &[dtnext_rules::grant::RewardBundle],
    ) -> ShardResult {
        dtnext_rules::recycle::boost(&mut self.player, package, now, room_slot_id, costs)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::boost_recycle_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setPrivateDormOwner —— 未知宿舍/缺 id 时返回空 delta（200）。
    pub(crate) fn set_private_dorm_owner_response(
        &mut self,
        slot_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_private_dorm_owner(&mut self.player, slot_id, char_inst_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            char_inst_id = char_inst_id,
            changed = outcome.changed,
            reject = ?outcome.reject,
            "setPrivateDormOwner"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_private_dorm_owner_body(part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn clean_room_slot_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::construction::clean_room_slot(&mut self.player, package, now, room_slot_id)?;
        tracing::info!(
            slot = room_slot_id,
            cleaned = outcome.is_none(),
            reject = ?outcome,
            "cleanRoomSlot"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::clean_room_slot_body(i64::from(outcome.is_some()), part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeRoom → 升级房间，响应 {playerDataDelta}。
    pub(crate) fn upgrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
        furniture: &FurnitureIndex,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| {
                let outcome = dtnext_rules::upgrade_room(state, package, now, room_slot_id, target_level)?;
                if outcome.upgraded {
                    dtnext_rules::diy::reproject_dorm_comfort(state, furniture, package, room_slot_id)?;
                }
                Ok(outcome)
            },
            |outcome| outcome.upgraded,
        )?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                target = target_level,
                reject = ?reject,
                "upgradeRoom rejected; returning empty delta"
            );
        }
        let labor_failure = matches!(
            outcome.reject.as_ref(),
            Some(UpgradeReject::CannotAfford { id, .. }) if id == "labor"
        )
        .then_some(LABOR_SYNC_FAILED_RESULT);
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_room_body(labor_failure, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeRoom → 完成建造/升级，响应 {playerDataDelta}（HTTP 202）。
    pub(crate) fn complete_upgrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
        furniture: &FurnitureIndex,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| {
                let outcome = dtnext_rules::construction::complete_upgrade_room_targeted(
                    state, package, room_slot_id, target_level, now,
                )?;
                if !outcome.completed.is_empty() {
                    dtnext_rules::diy::reproject_dorm_comfort(state, furniture, package, room_slot_id)?;
                }
                Ok(outcome)
            },
            |outcome| !outcome.completed.is_empty(),
        )?;
        tracing::info!(
            completed = outcome.completed.len(),
            event_building = outcome.event_building,
            "completeUpgradeRoom applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn degrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: Option<i64>,
        package: Option<&Package>,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let (_, payback) = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| {
                let outcome = dtnext_rules::construction::degrade_room_with_refund(
                    state, package, now, room_slot_id, target_level,
                )?;
                if outcome.0 {
                    dtnext_rules::diy::reproject_dorm_comfort(state, furniture, package, room_slot_id)?;
                }
                Ok(outcome)
            },
            |outcome| outcome.0,
        )?;
        let payback = Self::granted_items_json(&payback)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::degrade_room_body(&payback, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/buildRoom → 建造房间，响应 {playerDataDelta}。
    pub(crate) fn build_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| dtnext_rules::build_room(state, package, room_slot_id, room_id, now),
            |outcome| outcome.built,
        )?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                reject = ?reject,
                "buildRoom rejected; returning empty delta"
            );
        }
        let labor_failure = matches!(
            outcome.reject.as_ref(),
            Some(BuildReject::CannotAfford { id, .. }) if id == "labor"
        )
        .then_some(LABOR_SYNC_FAILED_RESULT);
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::build_room_body(labor_failure, part.as_bytes())),
            gzip: false,
        })
    }
}
