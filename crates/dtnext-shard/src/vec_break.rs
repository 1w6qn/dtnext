use dtnext_rules::vec_break::{self, BattleMode, StartBattle};
use serde_json::{json, to_vec, Value};

use super::{
    anyhow_to_shard, persist::OP_VEC_BREAK, response, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_vec_break(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, OP_VEC_BREAK, |player, package| {
            if let Some(package) = package {
                vec_break::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn vec_break_change_buff(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        buffs: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_VEC_BREAK, |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::change_buff(&mut player.player, package, activity_id, now, buffs)?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::vec_break_v2_change_buff_list_body(
                delta.as_bytes(),
            ))
        })
    }

    pub(super) fn vec_break_set_defend(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        stage_id: &str,
        slots: &Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_VEC_BREAK, |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::set_defend(
                &mut player.player,
                package,
                activity_id,
                stage_id,
                now,
                slots,
            )?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::vec_break_v2_set_defend_body(delta.as_bytes()))
        })
    }

    pub(super) fn vec_break_start(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        stage_id: &str,
        squad: &Value,
        assist: Option<&Value>,
    ) -> ShardResult {
        let mode = if assist.is_some() {
            BattleMode::Offense
        } else {
            BattleMode::Defense
        };
        let encoder = match mode {
            BattleMode::Offense => response::vec_break_v2_battle_start_body,
            BattleMode::Defense => response::vec_break_v2_defend_start_body,
        };
        let bytes = rand::random::<[u8; 16]>();
        let battle_id = format!(
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            u16::from_be_bytes([bytes[4], bytes[5]]),
            u16::from_be_bytes([bytes[6] & 0xf | 0x40, bytes[7]]),
            u16::from_be_bytes([bytes[8] & 0x3f | 0x80, bytes[9]]),
            u64::from_be_bytes([
                0, 0, bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
            ]),
        );
        self.commit_user_request_checked(uid, now, OP_VEC_BREAK, |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::start_battle(
                &mut player.player,
                package,
                now,
                StartBattle {
                    activity_id,
                    stage_id,
                    squad,
                    assist: assist.unwrap_or(&Value::Null),
                    mode,
                    battle_id: &battle_id,
                },
            )?;
            let delta = player.take_delta_part();
            Self::tower_bytes(encoder(
                0,
                &to_vec(&battle_id).map_err(json_error)?,
                0,
                0,
                false,
                false,
                delta.as_bytes(),
            ))
        })
    }

    pub(super) fn vec_break_finish(
        &mut self,
        uid: &str,
        now: i64,
        mode: BattleMode,
        data: &str,
        battle_data: &Value,
    ) -> ShardResult {
        let encoder = match mode {
            BattleMode::Offense => response::vec_break_v2_battle_finish_body,
            BattleMode::Defense => response::vec_break_v2_defend_finish_body,
        };
        self.commit_user_request_checked(uid, now, OP_VEC_BREAK, |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            let outcome = vec_break::finish_battle(
                &mut player.player,
                package,
                now,
                mode,
                data,
                battle_data,
            )?;
            let delta = player.take_delta_part();
            let unlocked = to_vec(&outcome.unlocked_stages).map_err(json_error)?;
            let push = (!outcome.medals.is_empty())
                .then(|| {
                    to_vec(&[json!({"path":"medalFinish","payload":{"idList":outcome.medals}})])
                })
                .transpose()
                .map_err(json_error)?;
            Self::tower_bytes(encoder(
                i64::from(!outcome.accepted),
                0,
                b"0",
                b"0",
                b"[]",
                b"[]",
                b"[]",
                &unlocked,
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                false,
                None,
                outcome.ms_before,
                outcome.ms_after,
                outcome.fin_ts,
                push.as_deref(),
                delta.as_bytes(),
            ))
        })
    }

    pub(super) fn vec_break_season_record(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let seasons = vec_break::season_record(&mut player.player, package.as_deref(), now);
        let delta = player.take_delta_part();
        Self::tower_bytes(response::vec_break_v2_get_season_record_body(
            &to_vec(&seasons).map_err(json_error)?,
            delta.as_bytes(),
        ))
    }
}

fn content_unavailable() -> ShardError {
    ShardError::unavailable("矢量突破内容包不可用")
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
