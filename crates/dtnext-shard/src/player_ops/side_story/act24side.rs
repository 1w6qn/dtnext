use super::Act24SideCommand;
use dtnext_rules::act24side;

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act24side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT24SIDE, act24side::refresh)
    }
}

player_operation! {
    Act24Side { activity_id: String, command: Act24SideCommand } [Ordinary] |worker, uid, now| {
        let id = activity_id.as_str();
        match command {
            Act24SideCommand::BattleStart {
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
            } => {
                worker.quest_battle_start(uid, now, crate::quest_battle::StartEntry {
                    stage: &stage_id,
                    start_ts: None,
                    squad: &squad,
                    options: dtnext_rules::BattleStartOptions {
                        use_practice_ticket,
                        assist_friend: assist_friend.as_deref(),
                        is_replay,
                        is_retro: false,
                    },
                    provider_uid: provider_uid.as_deref(),
                    provider_is_friend,
                    native_assist: None,
                    six_star_tags: None,
                    act24_id: Some(id),
                    auto_deploy: None,
                })
            }
            Act24SideCommand::BattleFinish { data, battle_data } => {
                worker.quest_battle_finish(
                    uid,
                    now,
                    data.as_deref(),
                    Some(id),
                    battle_data.as_ref(),
                    false,
                    false,
                )
            }
        }
    }
}
