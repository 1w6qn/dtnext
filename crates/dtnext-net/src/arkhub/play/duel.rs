mod join;
pub(in super::super) use join::{joined_packet, table_duel};

use super::super::duel_round::{
    DuelConfig, DuelStage, Lineup, RoundResult, BATTLE, LOADING, PREPARE, SETTLE,
};
use super::super::{multiplayer, pixel, scene};
use super::*;

const DUEL_UNAVAILABLE: u64 = 204;
const DUEL_FINISHED: u64 = 205;
const DUEL_BATTLE: u64 = 0x800;

impl PlayState {
    fn can_join_duel(&self) -> bool {
        self.battle_id().is_none() && self.capture_id.is_none() && self.multiplayer_mode.is_none()
    }

    pub(in super::super) fn battle_id(&self) -> Option<u64> {
        self.duel
            .as_ref()
            .map(|duel| duel.battle_id)
            .or(self.multiplayer_id)
    }
}

#[derive(Clone)]
pub(super) struct Duel {
    id: String,
    battle_id: u64,
    config: DuelConfig,
    stage: DuelStage,
    wins: u64,
    started: bool,
    lineup: Lineup,
    results: Vec<RoundResult>,
}

impl Duel {
    fn matches(&self, duel_id: Option<&str>, battle_id: Option<u64>) -> bool {
        duel_id == Some(self.id.as_str()) && battle_id == Some(self.battle_id)
    }

    fn stage_packet(&self, uid: &str) -> Packet {
        let mut body = self.stage.body();
        if self.stage.kind == BATTLE {
            body.bytes(5, self.lineup.battle_entry(uid).as_slice());
        }
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}

pub(in super::super) async fn poll_duel(session: &mut Session, context: &Context) -> Vec<Packet> {
    let Some(duel) = session.play.duel.as_mut() else {
        return multiplayer::poll(session, context).await;
    };
    if Instant::now() < duel.stage.deadline {
        return Vec::new();
    }
    if duel.stage.kind == PREPARE {
        duel.stage.change(context, BATTLE, duel.config.battle_ms);
        return vec![duel.stage_packet(&session.uid)];
    }
    if !cancel_duel(context, &session.uid, duel.battle_id).await {
        return Vec::new();
    }
    duel.stage.change(context, SETTLE, 0);
    let mut body = duel.stage.body();
    body.bytes(6, code_body(2).as_slice());
    session.play.duel = None;
    session.state_mask &= !DUEL_BATTLE;
    vec![
        packet(DUEL_STAGE_CHANGE_NOTIFY, body),
        player_alter(Some(session.state_mask), None, None),
    ]
}

pub(in super::super) async fn resume_duel(session: &mut Session, context: &Context) -> Vec<Packet> {
    if let Some(duel) = &session.play.duel {
        return vec![duel.stage_packet(&session.uid)];
    }
    session.play.multiplayer_revision = None;
    multiplayer::poll(session, context).await
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    if frame.sub_id != JOIN_DUEL_REQ && session.play.multiplayer_mode.is_some() {
        return multiplayer::dispatch(session, context, frame).await;
    }
    match frame.sub_id {
        JOIN_DUEL_REQ => join::join_duel(session, context, frame).await,

        START_DUEL_REQ => start(session, frame),
        DUEL_ROUND_RESULT_REPORT_REQ => {
            let request = fields(&frame.body)?;
            Ok(report_round(session, context, &request).await)
        }
        _ => update(session, context, frame).await,
    }
}

fn start(session: &mut Session, frame: &Frame) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    let Some(duel) = session
        .play
        .duel
        .as_mut()
        .filter(|d| d.stage.kind == LOADING && d.matches(request.string(1), request.num(2)))
    else {
        return Ok(vec![sequenced(
            START_DUEL_RESP,
            sequence,
            code_body(DUEL_FINISHED),
        )]);
    };
    duel.started = true;
    session.state_mask |= DUEL_BATTLE;
    Ok(vec![
        sequenced(START_DUEL_RESP, sequence, code_body(OK)),
        player_alter(Some(session.state_mask), None, None),
    ])
}

async fn update(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let request = fields(&frame.body)?;
    let Some(duel) = session.play.duel.as_mut() else {
        return Ok(match frame.sub_id {
            CANCEL_DUEL_REQ | LEAVE_DUEL_REQ | UPLOAD_BATTLE_DATA_REQ => Vec::new(),
            _ => vec![error_packet(DUEL_FINISHED)],
        });
    };
    match frame.sub_id {
        CANCEL_DUEL_REQ if request.num(1) == Some(duel.config.mode) && !duel.started => {
            Ok(leave(duel.battle_id, session, context, frame.sub_id).await)
        }
        LEAVE_DUEL_REQ if duel.matches(request.string(1), request.num(2)) => {
            Ok(leave(duel.battle_id, session, context, frame.sub_id).await)
        }
        LOADING_FINISH_REQ if duel.matches(request.string(1), request.num(2)) && duel.started => {
            if duel.stage.kind != LOADING {
                return Ok(Vec::new());
            }
            duel.stage.change(context, PREPARE, duel.config.prepare_ms);
            Ok(vec![duel.stage_packet(&session.uid)])
        }
        ROUND_PREPARE_REQ
            if request.num(1) == Some(duel.battle_id) && duel.stage.kind == PREPARE =>
        {
            if !duel.lineup.prepare(&request)? {
                return Ok(vec![error_packet(DUEL_UNAVAILABLE)]);
            }
            if request.num(2) != Some(1) {
                return Ok(Vec::new());
            }
            duel.stage.change(context, BATTLE, duel.config.battle_ms);
            Ok(vec![duel.stage_packet(&session.uid)])
        }
        UPLOAD_BATTLE_DATA_REQ if request.num(1) == Some(duel.battle_id) => Ok(Vec::new()),
        _ => Ok(vec![error_packet(DUEL_FINISHED)]),
    }
}

async fn leave(
    battle_id: u64,
    session: &mut Session,
    context: &Context,
    sub_id: u64,
) -> Vec<Packet> {
    if !cancel_duel(context, &session.uid, battle_id).await {
        return vec![error_packet(DUEL_FINISHED)];
    }
    session.play.duel = None;
    if sub_id == CANCEL_DUEL_REQ {
        return Vec::new();
    }
    session.state_mask &= !DUEL_BATTLE;
    vec![player_alter(Some(session.state_mask), None, None)]
}

async fn cancel_duel(context: &Context, uid: &str, battle_id: u64) -> bool {
    let result = command(context, uid, "cancelDuel", json!({"battleId": battle_id})).await;
    result_code(result.as_ref(), DUEL_FINISHED) == OK
}

async fn report_round(
    session: &mut Session,
    context: &Context,
    request: &Fields<'_>,
) -> Vec<Packet> {
    let Some(duel) = session
        .play
        .duel
        .as_mut()
        .filter(|d| request.num(1) == Some(d.battle_id))
    else {
        return vec![error_packet(DUEL_FINISHED)];
    };
    let round = request.num(2).unwrap_or_default();
    let winner = request.string(3).filter(|winner| !winner.is_empty());
    let final_report = winner.is_none() && request.bytes(4).is_some();
    if duel.stage.kind != BATTLE || (round != 0 && round != duel.stage.round) {
        return vec![error_packet(DUEL_FINISHED)];
    }
    if (winner.is_none() && !final_report) || winner.is_some_and(|winner| winner.len() > 64) {
        return vec![error_packet(DUEL_FINISHED)];
    }
    let round_result = RoundResult::new(
        winner.map(str::to_owned),
        std::iter::once((session.uid.as_str(), &duel.lineup)),
    );
    let wins = duel.wins + u64::from(winner == Some(session.uid.as_str()));
    let max_rounds = duel.config.max_rounds;
    let round = duel.stage.round;
    let win = wins > max_rounds / 2;
    let can_win = wins + (max_rounds - round) > max_rounds / 2;
    if !final_report && !win && can_win && round < max_rounds {
        duel.wins = wins;
        duel.stage.round += 1;
        duel.results.push(round_result);
        duel.lineup.next_round();
        duel.stage.change(context, PREPARE, duel.config.prepare_ms);
        return vec![duel.stage_packet(&session.uid)];
    }
    let result = command(
        context,
        &session.uid,
        "settleDuel",
        json!({
            "battleId": duel.battle_id, "modeType": duel.config.mode, "win": win,
        }),
    )
    .await;
    let code = result_code(result.as_ref(), DUEL_FINISHED);
    let Some(result) = result.as_ref().filter(|_| code == OK) else {
        return vec![error_packet(if code == 305 { DUEL_FINISHED } else { code })];
    };
    duel.results.push(round_result);
    duel.stage.change(context, SETTLE, 0);

    let settlement = duel.settlement(&session.uid, win, result);
    session.play.duel = None;
    session.state_mask &= !DUEL_BATTLE;
    let mut output = vec![
        settlement,
        player_alter(
            Some(session.state_mask),
            result["coin"].as_u64(),
            settlement_items(result),
        ),
    ];
    if let Some(flag) = result["unlockedGuide"].as_str() {
        output.push(scene::guide_change(session, flag, 1));
    }
    if let Some(id) = result["npcPixelArt"].as_str() {
        output.push(pixel::npc_reward(session, context, id).await);
    }

    output
}

impl Duel {
    fn settlement(&self, uid: &str, win: bool, result: &Value) -> Packet {
        let mut settlement = ProtoBuilder::new();
        settlement.varint(1, u64::from(win));
        if win {
            settlement.string(2, uid);
        } else if let Some(winner) = self.results.last().and_then(|row| row.winner.as_ref()) {
            settlement.string(2, winner);
        }
        reward_items(&mut settlement, 3, result);
        for round in &self.results {
            settlement.bytes(4, round.packet_body().as_slice());
        }
        let mut body = self.stage.body();
        body.bytes(6, settlement.as_slice());

        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}
