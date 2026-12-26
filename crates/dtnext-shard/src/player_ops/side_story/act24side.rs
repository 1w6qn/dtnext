use super::Act24SideCommand;
use dtnext_rules::act24side;

use crate::{persist, response, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act24side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT24SIDE, act24side::refresh)
    }
}

player_operation! {
    Act24Side { activity_id: String, command: Act24SideCommand } [Ordinary] |worker, uid, now| {
        let id = activity_id.as_str();
        let command = match command {
            Act24SideCommand::BattleStart {
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
            } => {
                return worker.quest_battle_start(uid, now, crate::quest_battle::StartEntry {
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
                return worker.quest_battle_finish(
                    uid,
                    now,
                    data.as_deref(),
                    Some(id),
                    battle_data.as_ref(),
                    false,
                    false,
                )
            }
            command => command,
        };
        worker.commit_package_request(uid, now, persist::OP_ACT24SIDE, "狩猎活动内容包不可用", |player, package| {
            let state = &mut player.player;
            let body = match command {
                Act24SideCommand::Eat { meal } => {
                    let status = act24side::eat(state, package, id, now, &meal)?;
                    response::act24side_eat_body(status, player.take_delta_part().as_bytes())
                }
                Act24SideCommand::SetTool { tools } => {
                    act24side::set_tools(state, package, id, now, &tools)?;
                    response::act24side_set_tool_body(player.take_delta_part().as_bytes())
                }
                Act24SideCommand::Alchemy { gacha_box, items } => {
                    let seed = crate::training_battle_id(now, uid);
                    let items =
                        act24side::alchemy(state, package, id, now, &gacha_box, &items, &seed)?;
                    let rewards = serde_json::to_vec(&items)?;
                    response::act24side_alchemy_body(&rewards, player.take_delta_part().as_bytes())
                }
                Act24SideCommand::GetHuntCollectRewards => {
                    let items = act24side::collect_hunt_rewards(state, package, id, now)?;
                    let rewards = serde_json::to_vec(&items)?;
                    response::act24side_get_hunt_collect_rewards_body(
                        &rewards,
                        player.take_delta_part().as_bytes(),
                    )
                }
                Act24SideCommand::BattleStart { .. } | Act24SideCommand::BattleFinish { .. } => {
                    unreachable!()
                }
            };
            Ok(body)
        })
    }
}
