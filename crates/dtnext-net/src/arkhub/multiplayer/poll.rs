use serde_json::{json, Value};

use super::{clear, Game, MATCHING, OK};
use crate::arkhub::duel_round::{BATTLE, LOADING, SETTLE};
use crate::arkhub::messages::DUEL_STAGE_CHANGE_NOTIFY;
use crate::arkhub::play::{joined_packet, player_alter, reward_items, settlement_items};
use crate::arkhub::{code_body, command, packet, Context, Packet, Session};

struct Settlement {
    battle_id: u64,
    mode: u64,
    win: bool,
    terminated: bool,
}

pub(in crate::arkhub) async fn poll(session: &mut Session, context: &Context) -> Vec<Packet> {
    let Some(mode) = session.play.multiplayer_mode else {
        return Vec::new();
    };
    let uid = &session.uid;
    let settlement = {
        let mut duels = context.state.arkhub.duels.lock().expect("ArkHub duels");
        duels.clean();
        let candidate = duels.games.values_mut().find(|game| {
            game.config.mode == mode
                && game.players.get(uid).is_some_and(|player| !player.finished)
                && session
                    .play
                    .multiplayer_id
                    .is_none_or(|id| game.battle_id == id)
        });
        let Some(game) = candidate else {
            if duels.refresh_waiting(session, mode) {
                return Vec::new();
            }
            return vec![clear(session)];
        };
        game.advance(context);
        let revision = (game.stage.kind, game.stage.round);
        if session.play.multiplayer_id.is_none() && game.stage.kind == LOADING {
            session.play.multiplayer_id = Some(game.battle_id);
            session.play.multiplayer_revision = Some(revision);
            session.state_mask &= !MATCHING;
            return vec![
                joined_packet(
                    &game.info,
                    &game.id,
                    game.battle_id,
                    &game.config,
                    &game.stage,
                ),
                player_alter(Some(session.state_mask), None, None),
            ];
        }
        if game.stage.kind != SETTLE {
            if session.play.multiplayer_revision.replace(revision) == Some(revision) {
                return Vec::new();
            }
            return vec![game.stage_packet(uid, &Value::Null)];
        }
        Settlement {
            battle_id: game.battle_id,
            mode,
            win: game.winner.as_deref() == Some(uid),
            terminated: game.terminated,
        }
    };
    settle(session, context, settlement).await
}

async fn settle(session: &mut Session, context: &Context, settlement: Settlement) -> Vec<Packet> {
    let uid = &session.uid;
    let Settlement {
        battle_id,
        mode,
        win,
        terminated,
    } = settlement;
    let result = if terminated {
        Value::Null
    } else {
        let Some(result) = command(
            context,
            uid,
            "settleMultiplayerDuel",
            json!({"battleId": battle_id, "modeType": mode, "win": win}),
        )
        .await
        .filter(|result| result["code"] == OK) else {
            return Vec::new();
        };
        result
    };
    let mut output = Vec::new();
    if let Some(game) = context
        .state
        .arkhub
        .duels
        .lock()
        .expect("ArkHub duels")
        .games
        .get_mut(&battle_id)
    {
        output.push(game.stage_packet(uid, &result));
        game.players
            .get_mut(uid)
            .expect("registered duelist")
            .finished = true;
    }
    clear(session);
    output.push(player_alter(
        Some(session.state_mask),
        result["coin"].as_u64(),
        settlement_items(&result),
    ));
    output
}

impl Game {
    fn stage_packet(&self, uid: &str, reward: &Value) -> Packet {
        let mut body = self.stage.body();
        if self.stage.kind == BATTLE {
            for (uid, player) in &self.players {
                body.bytes(5, player.lineup.battle_entry(uid).as_slice());
            }
        }
        if self.stage.kind == SETTLE {
            let mut result = code_body(if self.terminated {
                2
            } else {
                u64::from(self.winner.as_deref() == Some(uid))
            });
            if let Some(winner) = &self.winner {
                result.string(2, winner);
            }
            reward_items(&mut result, 3, reward);
            for round in &self.rounds {
                result.bytes(4, round.packet_body().as_slice());
            }
            body.bytes(6, result.as_slice());
        }
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}
