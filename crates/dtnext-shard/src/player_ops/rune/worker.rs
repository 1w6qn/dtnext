use crate::*;
use crate::persist::{
    OP_RECAL_RUNE_BATTLE_FINISH, OP_RECAL_RUNE_BATTLE_START, OP_RECAL_RUNE_SEASON_REWARD,
};

impl ShardWorker {
    // 其它历史模式仍使用此兼容值；危机合约实时开局改为独立战斗号。
    const CRISIS_BATTLE_ID: &'static str = "abcdefgh-1234-5678-a1b2c3d4e5f6";

    pub(super) fn recal_rune_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        stage_id: &str,
        runes: &[String],
    ) -> ShardResult {
        let tables = self.resources.recal_rune.clone();
        self.commit_user_request_checked(uid, now, OP_RECAL_RUNE_BATTLE_START, |player, _| {
            dtnext_rules::recal_rune_battle_start(
                &mut player.player, &tables, season_id, stage_id, runes, now,
            )?;
            let part = player.take_delta_part();
            tracing::info!(
                season_id,
                stage_id,
                runes = runes.len(),
                "recalRune battleStart"
            );
            let battle_id = serde_json::to_vec(Self::CRISIS_BATTLE_ID).unwrap_or_default();
            Ok(ShardReply::plain(response::recal_rune_battle_start_body(
                0,
                &battle_id,
                part.as_bytes(),
            )))
        })
    }

    pub(super) fn recal_rune_battle_finish(&mut self, uid: &str, now: i64, data: Option<&str>) -> ShardResult {
        let tables = self.resources.recal_rune.clone();
        self.commit_user_request_checked(uid, now, OP_RECAL_RUNE_BATTLE_FINISH, |player, package| {
            let login_time = dtnext_rules::login_time_of(&mut player.player);
            let outcome = dtnext_rules::recal_rune_battle_finish(
                &mut player.player, &tables, package, login_time, data, now,
            )?;
            let part = player.take_delta_part();
            tracing::info!(
                season_id = %outcome.season_id,
                stage_id = %outcome.stage_id,
                score = outcome.score,
                new_record = outcome.new_record,
                "recalRune battleFinish"
            );
            let season_id = serde_json::to_vec(&outcome.season_id).unwrap_or_default();
            let stage_id = serde_json::to_vec(&outcome.stage_id).unwrap_or_default();
            let runes = serde_json::to_vec(&outcome.runes).unwrap_or_default();
            Ok(ShardReply::plain(response::recal_rune_battle_finish_body(
                &season_id,
                &stage_id,
                outcome.state,
                outcome.score,
                outcome.new_record,
                &runes,
                outcome.hp,
                outcome.ts,
                part.as_bytes(),
            )))
        })
    }

    pub(super) fn recal_rune_gain_season_reward(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        reward_type: i64,
    ) -> ShardResult {
        let tables = self.resources.recal_rune.clone();
        self.commit_event_request(uid, now, OP_RECAL_RUNE_SEASON_REWARD, |player, package| {
            let outcome = dtnext_rules::recal_rune_gain_season_reward(
                &mut player.player, &tables, package, now, season_id, reward_type,
            )?;
            let part = player.take_delta_part();
            tracing::info!(
                season_id,
                reward_type,
                items = outcome.items.len(),
                changed = outcome.changed,
                "recalRune gainSeasonReward"
            );
            let items = Self::granted_items_json(&outcome.items)?;
            Ok(ShardReply::plain(response::recal_rune_gain_season_reward_body(
                &items,
                part.as_bytes(),
            )))
        })
    }
}
