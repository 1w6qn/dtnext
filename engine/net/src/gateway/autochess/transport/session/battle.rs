use std::io;

use serde_json::{json, Value};

use crate::gateway::autochess::{
    protocol::battle::{self, PreparationStatus, PurchaseResult},
    codec::{message_id as wire, BattleRequest, Frame},
    projection::{number, string, BattleProjection as View},
};

use super::super::{
    battle_command, finish_boss_frames, position_adds_full_preparation, scene_changed,
    scene_notice_frame, send, send_beacon_gifts, send_history, send_update, teammate_changed,
    Reply, LOG_TARGET,
};
use super::{Flow, Session};

impl Session<'_> {
    pub(super) async fn handle_battle(&mut self, frame: Frame) -> io::Result<Flow> {
        let Some(request) =
            BattleRequest::decode(frame.message_id, &frame.body, self.ticket.legacy_season)?
        else {
            return Ok(Flow::Continue);
        };
        if let BattleRequest::BossHistory { sequence } = request {
            send_history(self.writer, &self.snapshot, sequence, self.next_step).await?;
            return Ok(Flow::Continue);
        }
        let (command, mut args, kind) = battle_command(request, self.ticket.legacy_season);
        if self.ticket.cooperative {
            args["observer"] = self.snapshot["observer"].clone();
        }
        if matches!(kind, Reply::BossActions) {
            args["step"] = json!(self.next_step);
            args["frameRound"] = self.snapshot["round"].clone();
        }
        let loading_ready = command == "loadingReady";
        let trace_solo_resume = !self.ticket.cooperative
            && !self.ticket.legacy_season
            && matches!(command, "loadingReady" | "pause" | "resume");
        if loading_ready {
            tracing::debug!(
                target: LOG_TARGET,
                phase = string(&self.snapshot, "phase"),
                entries = args["roundEnemies"].as_array().map_or(0, Vec::len),
                "AutoChess received native loading readiness"
            );
        }
        let capture_report = (command == "selfBattleFinish"
            && !self.ticket.cooperative
            && !self.ticket.legacy_season)
            .then(|| self.capture.map(|capture| (capture.clone(), args.clone())))
            .flatten();
        let mut updated = match self.ticket.command(self.state, command, args).await {
            Ok(updated) => updated,
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                if loading_ready {
                    tracing::warn!(target: LOG_TARGET, %error, "AutoChess rejected native loading readiness");
                }
                if trace_solo_resume {
                    tracing::info!(
                        target: LOG_TARGET,
                        action = command,
                        branch = "invalid_input",
                        phase = string(&self.snapshot, "phase"),
                        round = number(&self.snapshot, "round"),
                        "Stronghold solo scene transition rejected"
                    );
                }
                self.reject_battle(kind).await?;
                return Ok(Flow::Continue);
            }
            Err(error) => return Err(error),
        };
        self.ticket
            .send_pending_chats(self.writer, &mut updated)
            .await?;
        if trace_solo_resume {
            self.trace_solo_transition(command, &updated);
        }
        if let Some((capture, report)) = capture_report {
            if let Err(error) = capture.record(&self.snapshot, &updated, &report) {
                tracing::warn!(target: LOG_TARGET, %error, "AutoChess local round capture failed");
            }
        }
        self.ticket
            .send_golden_chars(self.writer, &mut updated, number(&self.snapshot, "round"))
            .await?;
        self.reply_battle(command, kind, updated).await
    }

    fn trace_solo_transition(&self, command: &str, updated: &Value) {
        let branch = if updated["phaseExpired"] == true {
            "phase_expired"
        } else if command == "pause" && updated["phase"] == "paused" {
            "close_paused_scene"
        } else if updated != &self.snapshot {
            "phase_projection"
        } else {
            "unchanged"
        };
        tracing::info!(
            target: LOG_TARGET,
            action = command,
            branch,
            from_phase = string(&self.snapshot, "phase"),
            from_round = number(&self.snapshot, "round"),
            to_phase = string(updated, "phase"),
            to_round = number(updated, "round"),
            "Stronghold solo scene transition"
        );
    }

    async fn reject_battle(&mut self, kind: Reply) -> io::Result<()> {
        if let Reply::Purchase(id) = kind {
            send(
                self.writer,
                Frame {
                    message_id: wire::BATTLE_SHOP_BUY_DN,
                    body: PreparationStatus::encode_purchase_response(
                        id,
                        PurchaseResult::Failed,
                        None,
                        self.ticket.legacy_season,
                    )?,
                },
            )
            .await?;
        } else if !matches!(kind, Reply::BossActions | Reply::Silent) {
            send(
                self.writer,
                self.ticket.project(&self.snapshot, View::Phase)?,
            )
            .await?;
        }
        Ok(())
    }

    async fn reply_battle(
        &mut self,
        command: &str,
        kind: Reply,
        mut updated: Value,
    ) -> io::Result<Flow> {
        if updated["phaseExpired"] == true {
            updated.as_object_mut().unwrap().remove("phaseExpired");
            send(self.writer, self.ticket.project(&updated, View::Phase)?).await?;
            send_beacon_gifts(self.writer, &self.ticket, &updated, &mut self.seen_gifts).await?;
            if self.ticket.boss_active(&updated) {
                self.start_boss();
            }
            self.snapshot = updated;
            return Ok(Flow::Continue);
        }
        let notice = updated
            .as_object_mut()
            .and_then(|row| row.remove("sceneNotice"));
        let mut notice = notice
            .as_ref()
            .and_then(|value| scene_notice_frame(&updated, value, self.ticket.legacy_season))
            .transpose()?;
        if let Some(frame) = notice.take_if(|_| command != "shopUpgrade") {
            self.broadcast_notice(frame).await?;
        }

        let changed = updated != self.snapshot;
        let was_boss = self.ticket.boss_active(&self.snapshot);
        let old = std::mem::replace(&mut self.snapshot, updated);
        // 其他席位可能已结束领袖战，表情或观战响应也会先于定时步进带回新场景。
        let boss_ended = was_boss && !self.ticket.boss_active(&self.snapshot);
        if boss_ended && (self.ticket.cooperative || matches!(kind, Reply::BossActions)) {
            finish_boss_frames(self.writer, &self.snapshot, self.next_step).await?;
            self.next_step = 0;
            send_update(self.writer, &self.ticket, &old, &self.snapshot).await?;
            if matches!(kind, Reply::Phase | Reply::BossActions | Reply::Silent) {
                self.send_gifts().await?;
                return Ok(Flow::Continue);
            }
        }
        if self.ticket.boss_active(&self.snapshot)
            && (!was_boss || old["round"] != self.snapshot["round"])
        {
            self.start_boss();
            if was_boss {
                send_update(self.writer, &self.ticket, &old, &self.snapshot).await?;
                self.send_gifts().await?;
                return Ok(Flow::Continue);
            }
        }
        if self.ticket.cooperative
            && !boss_ended
            && !matches!(kind, Reply::Phase)
            && (old["observer"] != self.snapshot["observer"]
                || scene_changed(&old, &self.snapshot)
                || old["specialPreparation"] != self.snapshot["specialPreparation"]
                || teammate_changed(&old, &self.snapshot))
        {
            send_update(self.writer, &self.ticket, &old, &self.snapshot).await?;
        }
        if command == "specialPreparationPick" && !self.ticket.cooperative {
            let special = &self.snapshot["specialPreparation"];
            let player_index = number(&self.snapshot, "seat") as u8;
            let pick =
                self.ticket
                    .preparation_pick(special, player_index, &special["playersQueue"][0]);
            send(self.writer, pick).await?;
        }
        if let Flow::Close = self.send_reply(command, kind, &old, changed).await? {
            return Ok(Flow::Close);
        }
        // 商店通知要等客户端收到新的商店等级后才能校验。
        if let Some(frame) = notice {
            self.broadcast_notice(frame).await?;
        }
        if changed {
            self.send_gifts().await?;
        }
        Ok(Flow::Continue)
    }

    async fn broadcast_notice(&mut self, frame: Frame) -> io::Result<()> {
        self.ticket
            .share_scene_notice(number(&self.snapshot, "round"), &frame);
        send(self.writer, frame).await
    }

    async fn send_reply(
        &mut self,
        command: &str,
        kind: Reply,
        old: &Value,
        changed: bool,
    ) -> io::Result<Flow> {
        let frame = match kind {
            Reply::Phase => return self.send_phase_reply(command, old, changed).await,
            Reply::BossActions | Reply::Silent => return Ok(Flow::Continue),
            Reply::Preparation if command == "selfChoicePick" => {
                self.ticket.project(&self.snapshot, View::OwnPreparation)?
            }
            Reply::Preparation if command == "shopRefresh" && !self.ticket.legacy_season => {
                send(
                    self.writer,
                    self.ticket.project(&self.snapshot, View::Preparation)?,
                )
                .await?;
                self.ticket.project(&self.snapshot, View::Frozen(false))?
            }
            Reply::Preparation => self.ticket.project(&self.snapshot, View::Preparation)?,
            Reply::Position(reserve_tokens) => {
                if position_adds_full_preparation(
                    &old["economy"],
                    &self.snapshot["economy"],
                    self.ticket.legacy_season,
                    self.ticket.cooperative,
                ) {
                    // 上阵后释放的排队奖励不会出现在位置回执中。
                    send(
                        self.writer,
                        self.ticket.project(&self.snapshot, View::Preparation)?,
                    )
                    .await?;
                }
                self.ticket
                    .project(&self.snapshot, View::Position(&reserve_tokens))?
            }
            Reply::Purchase(id) => self.ticket.project(&self.snapshot, View::Purchase(id))?,
            Reply::Frozen(frozen) => self.ticket.project(&self.snapshot, View::Frozen(frozen))?,
        };
        send(self.writer, frame).await?;
        Ok(Flow::Continue)
    }

    async fn send_phase_reply(
        &mut self,
        command: &str,
        old: &Value,
        changed: bool,
    ) -> io::Result<Flow> {
        if changed && self.ticket.cooperative && !matches!(command, "observe" | "cancelObserve") {
            send_update(self.writer, &self.ticket, old, &self.snapshot).await?;
            return Ok(Flow::Continue);
        }
        if command == "pause"
            && !self.ticket.cooperative
            && !self.ticket.legacy_season
            && self.snapshot["phase"] == "paused"
        {
            // 暂离后由新连接恢复。旧场景的迟到放弃请求不能结算保留中的对局。
            send(
                self.writer,
                Frame {
                    message_id: wire::BATTLE_PLAYER_KICK_DN,
                    body: vec![battle::SCENE_END_QUIT],
                },
            )
            .await?;
            return Ok(Flow::Close);
        }
        let solo = !self.ticket.cooperative && !self.ticket.legacy_season;
        if solo
            && command == "resume"
            && old["phase"] == "battle"
            && self.snapshot["phase"] == "battle"
            && old["round"] == self.snapshot["round"]
        {
            // 已在本轮作战的连接不能因恢复重传再次加载敌波或领袖首帧。
            return Ok(Flow::Continue);
        }
        // 机变选择与战报重传可能发生在规则已提交、客户端尚未收到整备视图时。
        let resend_preparation = solo
            && matches!(command, "resume" | "specialPreparationPick" | "selfBattleFinish")
            && matches!(
                string(&self.snapshot, "phase"),
                "preparation" | "specialPreparation"
            );
        if resend_preparation
            || changed
            || (self.snapshot["phase"] == "finished"
                && matches!(command, "selfBattleFinish" | "helpBattleFinish" | "quit"))
        {
            send(
                self.writer,
                self.ticket.project(&self.snapshot, View::Phase)?,
            )
            .await?;
        }
        Ok(Flow::Continue)
    }
}
