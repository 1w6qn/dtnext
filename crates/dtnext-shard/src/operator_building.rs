mod room_management;

use crate::{building, persist, ShardError, ShardWorker};
use dtnext_core::operations::building::{
    FastForward, FastForwardError as Error, FastForwardResult, MAX_DELTA_TIME,
};
use dtnext_rules::ext::{ext_get_i64, ext_set_i64};
use serde_json::json;

const SERIAL: &[&str] = &["building", "fastForwardSerial"];

impl ShardWorker {
    pub(super) fn control_building_fast_forward(
        &mut self, uid: &str, now: i64, edit: FastForward,
    ) -> FastForwardResult {
        if !(1..=MAX_DELTA_TIME).contains(&edit.delta_time)
            || edit.expected_serial.is_some_and(|serial| serial < 0)
            || uid.is_empty()
            || uid.len() > 64
            || uid.chars().any(char::is_control)
        {
            return Err(Error::Invalid);
        }
        if self.store.is_none() || self.resources.package.is_none() {
            return Err(Error::Unavailable);
        }
        if !self.known_player(uid).map_err(|_| Error::Unavailable)? {
            return Err(Error::Missing);
        }
        let player = &mut self.player_mut(uid).map_err(|_| Error::Unavailable)?.player;
        if !player.contains(&["building"]) {
            return Err(Error::Missing);
        }
        if dtnext_rules::accrue::building_clock(player).is_some_and(|clock| clock > now) {
            return Err(Error::Conflict);
        }
        let serial = ext_get_i64(player, SERIAL).unwrap_or(0);
        let Some(expected) = edit.expected_serial else {
            return Ok(json!({"uid": uid, "deltaTime": edit.delta_time, "serial": serial,
                "applied": false, "serverTime": now}));
        };
        if expected != serial {
            return Err(Error::Conflict);
        }
        let serial = serial.checked_add(1).ok_or(Error::Conflict)?;
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, persist::OP_BUILDING_FAST_FORWARD, |staged, package| {
            ext_set_i64(&mut staged.player, SERIAL, serial)?;
            building::fast_forward(
                &mut staged.player,
                building::BuildingTickResources {
                    formulas: &resources.manufact_formulas,
                    constants: &resources.building_constants,
                    trading: &resources.trading,
                    clue: &resources.clue,
                    package,
                },
                now,
                edit.delta_time,
            )
            .map_err(|e| {
                tracing::warn!(uid, error = %e, "building fast-forward rolled back");
                ShardError::internal("基建快进未提交")
            })?;
            Self::tower_bytes(Vec::new())
        })
        .map_err(|_| Error::Unavailable)?;
        Ok(json!({"uid": uid, "deltaTime": edit.delta_time, "serial": serial,
            "applied": true, "serverTime": now}))
    }
}
