use crate::{persist, ShardError, ShardWorker};
use dtnext_ops::building::{
    FastForward, FastForwardError as Error, FastForwardResult, MAX_DELTA_TIME,
};
use dtnext_rules::ext::{ext_get_i64, ext_set_i64};
use serde_json::json;

const SERIAL: &[&str] = &["building", "fastForwardSerial"];

impl ShardWorker {
    pub(super) fn building_for_edit(&mut self, uid: &str) -> anyhow::Result<Option<&mut crate::PlayerState>> {
        anyhow::ensure!(
            self.store.is_some() && self.resources.package.is_some(),
            "基建管理需要状态库和内容包"
        );
        if !self.known_player(uid)? {
            return Ok(None);
        }
        let player = &mut self.player_mut(uid)?.player;
        Ok(player.contains(&["building"]).then_some(player))
    }

    pub(super) fn control_building_fast_forward(
        &mut self,
        uid: &str,
        now: i64,
        edit: FastForward,
    ) -> FastForwardResult {
        if !(1..=MAX_DELTA_TIME).contains(&edit.delta_time)
            || edit.expected_serial.is_some_and(|serial| serial < 0)
            || uid.is_empty()
            || uid.len() > 64
            || uid.chars().any(char::is_control)
        {
            return Err(Error::Invalid);
        }
        let player = self
            .building_for_edit(uid)
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Missing)?;
        if dtnext_rules::accrue::building_clock(player).is_some_and(|clock| clock > now) {
            return Err(Error::Conflict);
        }
        let serial = ext_get_i64(player, SERIAL).unwrap_or(0);
        let response = |serial, applied| {
            json!({
                "uid":uid, "deltaTime":edit.delta_time, "serial":serial,
                "applied":applied, "serverTime":now,
            })
        };
        let Some(expected) = edit.expected_serial else {
            return Ok(response(serial, false));
        };
        if expected != serial {
            return Err(Error::Conflict);
        }
        let serial = serial.checked_add(1).ok_or(Error::Conflict)?;
        let resources = self.resources.clone();
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_BUILDING_FAST_FORWARD,
            |staged, _| {
                ext_set_i64(&mut staged.player, SERIAL, serial)?;
                dtnext_rules::building_timeline::fast_forward(
                    &mut staged.player,
                    resources.building_tick(),
                    now,
                    edit.delta_time,
                )
                .map_err(|e| {
                    tracing::warn!(uid, error = %e, "building fast-forward rolled back");
                    ShardError::internal("基建快进未提交")
                })?;
                Ok(())
            },
        )
        .map_err(|_| Error::Unavailable)?;
        Ok(response(serial, true))
    }
}
