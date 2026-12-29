mod battle;
mod boss;

use std::{collections::BTreeSet, io, sync::Arc, time::Duration};

use serde_json::{json, Value};
use tokio::{
    net::tcp::{OwnedReadHalf, OwnedWriteHalf},
    sync::broadcast,
    time,
};

use crate::{
    autochess::{
        codec::{self, message_id as wire, Frame},
        native_capture::Capture,
        projection::{list, number, string, BattleProjection as View},
        team_protocol::{self as team, TeamRequest},
    },
    ServerState,
};

use super::{
    departure, gift_key, heartbeat_reply, next_peer_notice, next_solo_edit, send,
    send_beacon_gifts, send_update, team_command, teammate_changed, PeerSceneNotice, Ticket,
    BOSS_STEP_MS, IDLE_TIMEOUT, LOG_TARGET, MAX_PAYLOAD,
};

enum Flow {
    Continue,
    Close,
}

pub(super) struct Session<'a> {
    writer: &'a mut OwnedWriteHalf,
    state: &'a ServerState,
    capture: Option<&'a Arc<Capture>>,
    next_step: i32,
    catch_up: Option<(i64, i32)>,
    boss_tick: time::Interval,
    ticks: time::Interval,
    peer_notices: Option<broadcast::Receiver<PeerSceneNotice>>,
    seen_gifts: BTreeSet<(u8, i32)>,
    snapshot: Value,
    solo_edits: Option<broadcast::Receiver<String>>,
    ticket: Ticket<'a>,
}

impl<'a> Session<'a> {
    pub(super) async fn enter(
        writer: &'a mut OwnedWriteHalf,
        state: &'a ServerState,
        capture: Option<&'a Arc<Capture>>,
        mut ticket: Ticket<'a>,
        mut snapshot: Value,
        solo_edits: Option<broadcast::Receiver<String>>,
    ) -> io::Result<Self> {
        ticket.subscribe();
        if ticket.subscribed {
            ticket.update_connections(&mut snapshot);
        }
        ticket.legacy_season = snapshot["legacySeason"] == true;
        if !ticket.cooperative && !ticket.team && !ticket.legacy_season {
            tracing::info!(
                target: LOG_TARGET,
                phase = string(&snapshot, "phase"),
                round = number(&snapshot, "round"),
                branch = "initial_projection",
                "Stronghold solo scene entered"
            );
        }
        ticket.chat_revision = snapshot["revision"].as_u64().unwrap_or_default();
        let initial = ticket
            .project(&snapshot, View::Initial)
            .inspect_err(|error| {
                tracing::warn!(
                    target: LOG_TARGET,
                    team = ticket.team,
                    kind = ?error.kind(),
                    "AutoChess initial projection failed"
                );
            })?;
        send(writer, initial).await?;
        // 入场全量已包含现有赠礼，之后只提示新增赠礼。
        let seen_gifts = list(&snapshot["beaconGifts"])
            .filter_map(gift_key)
            .collect();
        let peer_notices = ticket.notice_receiver();
        let mut ticks = time::interval(Duration::from_secs(1));
        ticks.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        let mut boss_tick = time::interval(Duration::from_millis(BOSS_STEP_MS));
        boss_tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        // 仅接入快照携带追帧目标，首个步进前的表情或观战响应可能替换快照。
        let catch_up = snapshot["boss"]["elapsedStep"]
            .as_i64()
            .and_then(|step| i32::try_from(step).ok())
            .map(|step| (number(&snapshot, "round"), step));
        Ok(Self {
            writer,
            state,
            capture,
            next_step: 0,
            catch_up,
            boss_tick,
            ticks,
            peer_notices,
            seen_gifts,
            snapshot,
            solo_edits,
            ticket,
        })
    }

    pub(super) async fn run(&mut self, reader: &mut OwnedReadHalf) -> io::Result<()> {
        while let Some(frame) = self.next_frame(reader).await? {
            if frame.message_id == wire::HEARTBEAT_UP {
                send(self.writer, heartbeat_reply(frame)?).await?;
                continue;
            }
            let flow = if self.ticket.team {
                self.handle_team(frame).await?
            } else {
                self.handle_battle(frame).await?
            };
            if let Flow::Close = flow {
                break;
            }
        }
        Ok(())
    }

    async fn next_frame(&mut self, reader: &mut OwnedReadHalf) -> io::Result<Option<Frame>> {
        // 处理推送和步进时保留未读完的帧及其原始超时。
        let read = time::timeout(IDLE_TIMEOUT, codec::read_frame(reader, MAX_PAYLOAD));
        tokio::pin!(read);
        loop {
            tokio::select! {
                result = &mut read => return result?,
                _ = next_solo_edit(&mut self.solo_edits, self.ticket.join.uid), if self.solo_edits.is_some() => {
                    if self.solo_edits.is_some() {
                        self.refresh_solo_preparation().await?;
                    }
                }
                notice = next_peer_notice(&mut self.peer_notices), if self.peer_notices.is_some() => {
                    if let Some(notice) = notice.filter(|notice| {
                        notice.uid != self.ticket.join.uid && notice.round == number(&self.snapshot, "round")
                    }) {
                        send(self.writer, notice.frame).await?;
                    }
                }
                _ = self.boss_tick.tick(), if self.ticket.boss_active(&self.snapshot) => {
                    self.step_boss().await?;
                }
                _ = self.ticks.tick() => {
                    if let Flow::Close = self.tick().await? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    async fn refresh_solo_preparation(&mut self) -> io::Result<()> {
        if self.ticket.legacy_season || self.snapshot["phase"] != "preparation" {
            return Ok(());
        }
        let updated = self.ticket.command(self.state, "tick", json!({})).await?;
        if updated["phase"] == "preparation" && updated["round"] == self.snapshot["round"] {
            // 局部回包可能先更新了连接快照，仍须下发完整整备状态。
            send(
                self.writer,
                self.ticket.project(&updated, View::Preparation)?,
            )
            .await?;
            self.snapshot = updated;
        }
        Ok(())
    }

    async fn tick(&mut self) -> io::Result<Flow> {
        let end = number(&self.snapshot, "deadline");
        let due = (self.ticket.cooperative && !self.ticket.boss_active(&self.snapshot))
            || (end > 0
                && self.snapshot["phase"] != "battle"
                && self.ticket.clock.phase_time_seconds() >= end);
        if !due {
            return Ok(Flow::Continue);
        }
        let mut updated = self
            .ticket
            .command(
                self.state,
                "tick",
                json!({"observer":self.snapshot["observer"]}),
            )
            .await?;
        if updated["left"] == true {
            if self.ticket.team {
                send(self.writer, departure(&updated)).await?;
            }
            return Ok(Flow::Close);
        }
        self.ticket
            .send_pending_chats(self.writer, &mut updated)
            .await?;
        self.ticket
            .send_golden_chars(self.writer, &mut updated, number(&self.snapshot, "round"))
            .await?;
        if !self.ticket.cooperative
            || updated["revision"] != self.snapshot["revision"]
            || teammate_changed(&self.snapshot, &updated)
        {
            send_update(self.writer, &self.ticket, &self.snapshot, &updated).await?;
            send_beacon_gifts(self.writer, &self.ticket, &updated, &mut self.seen_gifts).await?;
        }
        if !self.ticket.boss_active(&self.snapshot) && self.ticket.boss_active(&updated) {
            self.start_boss();
        }
        self.snapshot = updated;
        Ok(Flow::Continue)
    }

    async fn handle_team(&mut self, frame: Frame) -> io::Result<Flow> {
        let Some(request) = TeamRequest::decode(frame.message_id, &frame.body)? else {
            return Ok(Flow::Continue);
        };
        if let TeamRequest::GetNameCard { request_id, uid } = request {
            let member = list(&self.snapshot["seats"])
                .find(|seat| seat["uid"] == uid)
                .or_else(|| (uid == self.ticket.join.uid).then_some(&self.snapshot));
            let card = member.map_or_else(|| "{}".to_owned(), |seat| seat["profile"].to_string());
            send(self.writer, team::name_card(request_id, &card)?).await?;
            return Ok(Flow::Continue);
        }
        let Some((command, args)) = team_command(request) else {
            return Ok(Flow::Continue);
        };
        match self.ticket.command(self.state, command, args).await {
            Ok(updated) if updated["left"] == true => {
                send(self.writer, departure(&updated)).await?;
                return Ok(Flow::Close);
            }
            Ok(mut updated) => {
                self.ticket
                    .send_pending_chats(self.writer, &mut updated)
                    .await?;
                send_update(self.writer, &self.ticket, &self.snapshot, &updated).await?;
                self.snapshot = updated;
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                send(
                    self.writer,
                    self.ticket.project(&self.snapshot, View::Phase)?,
                )
                .await?;
            }
            Err(error) => return Err(error),
        }
        Ok(Flow::Continue)
    }

    async fn send_gifts(&mut self) -> io::Result<()> {
        send_beacon_gifts(
            self.writer,
            &self.ticket,
            &self.snapshot,
            &mut self.seen_gifts,
        )
        .await
    }
}
