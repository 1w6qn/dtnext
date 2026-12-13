use dtnext_rules::{
    RuleError,
    multiplay_v3::{self, Action},
};
use serde_json::Value;
use dtnext_store::wal::AppendDurability;

use super::{ShardError, ShardReply, ShardResult, ShardWorker, persist};

impl ShardWorker {
    pub(super) fn refresh_multiplay_v3(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.is_none() {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_MULTIPLAY_V3, multiplay_v3::refresh)
    }

    pub(super) fn multiplay_v3_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let durability = if action == Action::SettleLike {
            if !self.store.as_ref().is_some_and(super::ShardStore::wal_usable) {
                return Err(ShardError::unavailable("促融共竞点赞需要可用的玩家日志"));
            }
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        self.commit_staged_request(uid, |player, package| {
            let package = package.ok_or_else(|| RuleError::internal("缺少促融共竞内容包"))?;
            let mut response =
                multiplay_v3::execute(&mut player.player, package, uid, now, action, args)?;
            if !matches!(
                action,
                Action::InviteReceive | Action::RecordOutcome
            ) {
                let delta: Value =
                    dtnext_json::from_str(&format!("{{{}}}", player.take_delta_part()))?;
                let fields = response
                    .as_object_mut()
                    .ok_or_else(|| ShardError::internal("无效的促融共竞响应"))?;
                fields.insert("playerDataDelta".into(), delta);
            }
            let bytes = serde_json::to_vec(&response)?;
            Ok(ShardReply::plain(bytes))
        }, |worker, staged, mut reply| {
            if action == Action::RecordOutcome {
                let messages = worker.reward_notices(uid, staged, now)?;
                if !messages.is_empty() {
                    let activity = args["activityId"].as_str().ok_or_else(|| RuleError::internal("缺少促融共竞活动 ID"))?;
                    let scene = args["sceneId"].as_str().ok_or_else(|| RuleError::internal("缺少促融共竞对局 ID"))?;
                    dtnext_rules::system_push::enqueue_scene_rewards(staged, activity, scene, messages)?;
                }
            } else if matches!(action, Action::BattleFinish | Action::GuideBattleFinish | Action::CommitAlbum) {
                worker.attach_reward_notices(uid, staged, now, &mut reply)?;
            }
            worker.append_player_result_durable(uid, now, persist::OP_MULTIPLAY_V3, staged, durability)?;
            Ok(reply)
        })
    }
}
