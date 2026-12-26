use dtnext_rules::{
    multiplay_v3::{self, Action},
    RuleError,
};
use dtnext_store::wal::AppendDurability;
use serde_json::Value;

use super::{persist, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn multiplay_v3_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        if action == Action::SettleLike
            && !self
                .store
                .as_ref()
                .is_some_and(super::ShardStore::wal_usable)
        {
            return Err(ShardError::unavailable("促融共竞点赞需要可用的玩家日志"));
        }
        let durability = match action {
            Action::BattleFinish | Action::RecordOutcome => super::commit::MULTIPLAYER_RECEIPT,
            Action::SettleLike => AppendDurability::Sync,
            _ => AppendDurability::Flush,
        };
        let write = crate::commit::PlayerWrite::new(now, persist::OP_MULTIPLAY_V3, durability);
        self.commit_with_receipt(
            uid,
            write,
            |player, package| {
                let package = package.ok_or_else(|| RuleError::internal("缺少促融共竞内容包"))?;
                let response =
                    multiplay_v3::execute(&mut player.player, package, uid, now, action, args)?;
                if matches!(action, Action::InviteReceive | Action::RecordOutcome) {
                    ShardReply::json(&response)
                } else {
                    ShardReply::json_with_delta(
                        &response,
                        &mut player.player,
                        &[],
                        "无效的促融共竞响应",
                    )
                }
            },
            |worker, staged, mut reply| {
                if action == Action::RecordOutcome {
                    let messages = worker.reward_notices(uid, staged, now)?;
                    if !messages.is_empty() {
                        let activity = args["activityId"]
                            .as_str()
                            .ok_or_else(|| RuleError::internal("缺少促融共竞活动 ID"))?;
                        let scene = args["sceneId"]
                            .as_str()
                            .ok_or_else(|| RuleError::internal("缺少促融共竞对局 ID"))?;
                        dtnext_rules::system_push::enqueue_scene_rewards(
                            staged, activity, scene, messages,
                        )?;
                    }
                } else if matches!(
                    action,
                    Action::BattleFinish | Action::GuideBattleFinish | Action::CommitAlbum
                ) {
                    worker.attach_reward_notices(uid, staged, now, &mut reply)?;
                }
                Ok(reply)
            },
        )
    }
}
