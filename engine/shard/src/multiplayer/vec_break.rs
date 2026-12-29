use dtnext_rules::vec_break::{self, BattleMode, StartBattle, Version};
use serde_json::{to_vec, Value};
use crate::activities::push;

use crate::{anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker};

pub(crate) fn operation(version: Version) -> u16 {
    match version {
        Version::Original => persist::OP_VEC_BREAK_ORIGINAL,
        Version::V2 => persist::OP_VEC_BREAK,
    }
}

impl ShardWorker {
    pub(crate) fn vec_break_change_buff(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        buffs: &[String],
    ) -> ShardResult {
        self.request(uid, now, persist::OP_VEC_BREAK).commit_action(|player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            vec_break::change_buff(&mut player.player, package, activity_id, now, buffs)?;
            Ok(player.delta_reply(response::challenge_modes_vec_break_v2_change_buff_list_body))
        })
    }

    pub(crate) fn vec_break_set_defend(
        &mut self,
        uid: &str,
        now: i64,
        version: Version,
        activity_id: &str,
        stage_id: &str,
        slots: &Value,
    ) -> ShardResult {
        self.request(uid, now, operation(version)).commit_action(|player, package| {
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
                Version::Original => response::challenge_modes_vec_break_original_set_defend_body,
                Version::V2 => response::challenge_modes_vec_break_v2_set_defend_body,
            }))
        })
    }

    pub(crate) fn vec_break_start(
        &mut self,
        uid: &str,
        now: i64,
        v2: Option<(&str, BattleMode)>,
        stage_id: &str,
        squad: &Value,
        assist: &Value,
    ) -> ShardResult {
        let version = if v2.is_some() { Version::V2 } else { Version::Original };
        let battle_id = crate::random_battle_id();
        self.request(uid, now, operation(version)).commit_action(|player, package| {
            let package = package.ok_or_else(content_unavailable)?;
            let encoder = if let Some((activity_id, mode)) = v2 {
                let request = StartBattle { version, activity_id, mode, stage_id, squad, assist, battle_id: &battle_id };
                vec_break::start_battle(&mut player.player, package, now, request)?;
                match mode {
                    BattleMode::Offense => response::challenge_modes_vec_break_v2_battle_start_body,
                    BattleMode::Defense => response::challenge_modes_vec_break_v2_defend_start_body,
                }
            } else {
                vec_break::start_original_battle(&mut player.player, package, now, stage_id, squad, assist, &battle_id)?;
                response::challenge_modes_vec_break_original_battle_start_body
            };
            player.json_delta_reply(&battle_id, encoder)
        })
    }

    pub(crate) fn vec_break_finish(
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
        self.request(uid, now, operation(version)).commit_action(|player, package| {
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
            let result = i64::from(!outcome.accepted);
            let body = if let Some(mode) = mode {
                let encoder = match mode {
                    BattleMode::Offense => response::challenge_modes_vec_break_v2_battle_finish_body,
                    BattleMode::Defense => response::challenge_modes_vec_break_v2_defend_finish_body,
                };
                encoder(
                    result, &unlocked, outcome.ms_before, outcome.ms_after, outcome.fin_ts,
                    push.as_deref(), delta.as_bytes(),
                )
            } else {
                response::challenge_modes_vec_break_original_battle_finish_body(
                    result, &to_vec(&outcome.rewards)?, &to_vec(&outcome.first_rewards)?,
                    &unlocked, push.as_deref(), delta.as_bytes(),
                )
            };
            Ok(ShardReply::plain(body))
        })
    }

    pub(crate) fn vec_break_season_record(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let seasons = vec_break::season_record(&mut player.player, package.as_deref(), now);
        player.json_delta_reply(&seasons, response::challenge_modes_vec_break_v2_get_season_record_body)
    }
}

fn content_unavailable() -> ShardError {
    ShardError::unavailable("矢量突破内容包不可用")
}
