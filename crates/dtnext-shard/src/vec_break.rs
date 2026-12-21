use dtnext_rules::vec_break::{self, BattleMode, StartBattle, Version};
use serde_json::{to_vec, Value};
use crate::activities::push;

use super::{anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker};

pub(super) fn operation(version: Version) -> u16 {
    match version {
        Version::Original => persist::OP_VEC_BREAK_ORIGINAL,
        Version::V2 => persist::OP_VEC_BREAK,
    }
}

impl ShardWorker {
    pub(super) fn vec_break_change_buff(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        buffs: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_VEC_BREAK, |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::change_buff(&mut player.player, package, activity_id, now, buffs)?;
            Ok(player.delta_reply(response::vec_break_v2_change_buff_list_body))
        })
    }

    pub(super) fn vec_break_set_defend(
        &mut self,
        uid: &str,
        now: i64,
        version: Version,
        activity_id: &str,
        stage_id: &str,
        slots: &Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, operation(version), |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::set_defend(
                &mut player.player,
                package,
                version,
                activity_id,
                stage_id,
                now,
                slots,
            )?;
            Ok(player.delta_reply(match version {
                Version::Original => response::vec_break_original_set_defend_body,
                Version::V2 => response::vec_break_v2_set_defend_body,
            }))
        })
    }

    pub(super) fn vec_break_start(
        &mut self,
        uid: &str,
        now: i64,
        v2: Option<(&str, BattleMode)>,
        stage_id: &str,
        squad: &Value,
        assist: &Value,
    ) -> ShardResult {
        let version = if v2.is_some() { Version::V2 } else { Version::Original };
        let battle_id = super::random_battle_id();
        self.commit_user_request_checked(uid, now, operation(version), |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            let Some((activity_id, mode)) = v2 else {
                vec_break::start_original_battle(&mut player.player, package, now, stage_id, squad, assist, &battle_id)?;
                let delta = player.take_delta_part();
                return Ok(ShardReply::plain(response::vec_break_original_battle_start_body(
                    0, &to_vec(&battle_id)?, delta.as_bytes(),
                )));
            };
            let request = StartBattle { version, activity_id, stage_id, squad, assist, mode, battle_id: &battle_id };
            vec_break::start_battle(&mut player.player, package, now, request)?;
            let encoder = match mode {
                BattleMode::Offense => response::vec_break_v2_battle_start_body,
                BattleMode::Defense => response::vec_break_v2_defend_start_body,
            };
            let delta = player.take_delta_part();
            Ok(ShardReply::plain(encoder(0, &to_vec(&battle_id)?, 0, 0, false, false, delta.as_bytes())))
        })
    }

    pub(super) fn vec_break_finish(
        &mut self,
        uid: &str,
        now: i64,
        mode: Option<BattleMode>,
        data: &str,
        battle_data: &Value,
    ) -> ShardResult {
        let version = match mode {
            Some(_) => Version::V2,
            None => Version::Original,
        };
        self.commit_user_request_checked(uid, now, operation(version), |player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            let outcome = vec_break::finish_battle(
                &mut player.player,
                package,
                now,
                version,
                mode,
                data,
                battle_data,
            )?;
            let delta = player.take_delta_part();
            let unlocked = to_vec(&outcome.unlocked_stages)?;
            let push = push::encode(push::medal_finish(&outcome.medals))?;
            macro_rules! finish {
                ($encode:expr, $rewards:expr, $first:expr $(, $extra:expr)*) => {
                    $encode(
                        i64::from(!outcome.accepted), 0, b"0", b"0", b"[]", $rewards, $first, &unlocked,
                        b"[]", b"[]", b"[]", b"[]", b"[]", b"[]", b"[]", false,
                        $($extra,)* push.as_deref(), delta.as_bytes(),
                    )
                };
            }
            let body = if let Some(mode) = mode {
                let encoder = match mode {
                    BattleMode::Offense => response::vec_break_v2_battle_finish_body,
                    BattleMode::Defense => response::vec_break_v2_defend_finish_body,
                };
                finish!(encoder, b"[]", b"[]", None, outcome.ms_before, outcome.ms_after, outcome.fin_ts)
            } else {
                finish!(
                    response::vec_break_original_battle_finish_body,
                    &to_vec(&outcome.rewards)?,
                    &to_vec(&outcome.first_rewards)?
                )
            };
            Ok(ShardReply::plain(body))
        })
    }

    pub(super) fn vec_break_season_record(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let seasons = vec_break::season_record(&mut player.player, package.as_deref(), now);
        player.json_delta_reply(&seasons, response::vec_break_v2_get_season_record_body)
    }
}

fn content_unavailable() -> ShardError {
    ShardError::unavailable("矢量突破内容包不可用")
}
