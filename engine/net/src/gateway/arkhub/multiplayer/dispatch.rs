use std::io;

use super::{clear, poll, Game};
use crate::gateway::arkhub::duel_round::{
    start_response, started, BATTLE, DUEL_FINISHED, DUEL_UNAVAILABLE, LOADING, PREPARE, SETTLE,
};
use crate::gateway::arkhub::messages::*;
use crate::gateway::arkhub::wire::{Frame, ProtoBuilder};
use crate::gateway::arkhub::{
    error_packet, fields, packet, with_sequence, Context, Fields, Packet, Session,
};

pub(in crate::gateway::arkhub) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let uid = &session.uid;
    let (sequence, req) = if frame.sub_id == START_DUEL_REQ {
        with_sequence(&frame.body)?
    } else {
        (&[][..], fields(&frame.body)?)
    };
    let mut output = Vec::new();
    {
        let mut duels = context.state.arkhub.duels.lock().expect("ArkHub duels");
        if frame.sub_id == CANCEL_DUEL_REQ
            && session.play.multiplayer_id.is_none()
            && req.num(1) == session.play.multiplayer_mode
        {
            duels.cancel_match(context, uid);
            clear(session);
            return Ok(vec![session.mask_packet()]);
        }
        let game = session
            .play
            .multiplayer_id
            .and_then(|id| duels.games.get_mut(&id));
        let Some(game) = game.filter(|game| game.players.contains_key(uid)) else {
            return Ok(vec![error_packet(DUEL_FINISHED)]);
        };
        let battle = req.string(1) == Some(game.id.as_str()) && req.num(2) == Some(game.battle_id);
        let expected = req.num(1) == Some(game.battle_id);
        let player = game.players.get_mut(uid).expect("registered duelist");
        match frame.sub_id {
            START_DUEL_REQ if battle && game.stage.kind == LOADING => {
                player.started = true;
                output = started(session, sequence);
            }
            START_DUEL_REQ => {
                return Ok(vec![start_response(sequence, DUEL_FINISHED)])
            }
            LOADING_FINISH_REQ if battle && player.started => player.loaded = true,
            LEAVE_DUEL_REQ if battle && game.stage.kind != SETTLE => game.terminate(context),
            ROUND_PREPARE_REQ if expected && game.stage.kind == PREPARE => {
                if !player.lineup.prepare(&req)? {
                    return Ok(vec![error_packet(DUEL_UNAVAILABLE)]);
                }
                let prepared = req.num(2) == Some(1);
                player.prepared = prepared;
                game.notify_prepared(context, uid, prepared);
            }
            DUEL_ROUND_RESULT_REPORT_REQ
                if expected
                    && game.stage.kind == BATTLE
                    && req.num(2) == Some(game.stage.round) =>
            {
                if !game.record_report(uid, &req) {
                    return Ok(vec![error_packet(DUEL_UNAVAILABLE)]);
                }
            }
            UPLOAD_BATTLE_DATA_REQ if expected => {}
            _ => return Ok(vec![error_packet(DUEL_FINISHED)]),
        }
    }
    output.extend(poll(session, context).await);
    Ok(output)
}

impl Game {
    fn notify_prepared(&self, context: &Context, uid: &str, prepared: bool) {
        let mut state = ProtoBuilder::new();
        state.string(1, uid).varint(2, u64::from(prepared));
        let mut body = ProtoBuilder::new();
        body.bytes(1, state.as_slice());
        for peer in self.players.keys().filter(|peer| *peer != uid) {
            context
                .state
                .arkhub
                .notify(peer, packet(ON_OTHER_PREPARE_CHANGE_NOTIFY, body.clone()));
        }
    }

    fn record_report(&mut self, uid: &str, req: &Fields<'_>) -> bool {
        let winner = req.string(3).filter(|winner| !winner.is_empty());
        if winner.is_some_and(|winner| !self.players.contains_key(winner))
            || (winner.is_none() && req.bytes(4).is_none())
        {
            return false;
        }
        let player = self.players.get_mut(uid).expect("registered duelist");
        let winner = winner.map(str::to_owned);
        if player
            .report
            .as_ref()
            .is_some_and(|previous| previous != &winner)
        {
            return false;
        }
        player.report = Some(winner);
        true
    }
}
