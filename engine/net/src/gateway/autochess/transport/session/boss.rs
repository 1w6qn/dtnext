use std::io;

use serde_json::{json, Value};

use crate::gateway::autochess::projection::{list, number, BattleProjection as View};

use super::super::{boss_step, finish_boss_frames, send, send_history, send_update, BOSS_STEP_MS};
use super::Session;

impl Session<'_> {
    pub(super) fn start_boss(&mut self) {
        self.next_step = 0;
        self.boss_tick.reset_immediately();
    }

    pub(super) async fn step_boss(&mut self) -> io::Result<()> {
        let frame_round = number(&self.snapshot, "round");
        if self.ticket.cooperative {
            self.tick_cooperative_boss(frame_round).await?;
        } else {
            self.advance_solo_boss(frame_round).await?;
        }
        if self.ticket.boss_active(&self.snapshot) {
            if number(&self.snapshot, "round") != frame_round {
                // 连接可能错过两场领袖战之间的休整，必须先下发新场景再从零步进。
                send(
                    self.writer,
                    self.ticket.project(&self.snapshot, View::Phase)?,
                )
                .await?;
                self.send_gifts().await?;
                self.start_boss();
            } else {
                send(self.writer, boss_step(&self.snapshot, self.next_step)?).await?;
                self.next_step += 1;
            }
        } else {
            finish_boss_frames(self.writer, &self.snapshot, self.next_step).await?;
            send(
                self.writer,
                self.ticket.project(&self.snapshot, View::Phase)?,
            )
            .await?;
            self.send_gifts().await?;
            self.next_step = 0;
        }
        Ok(())
    }

    async fn tick_cooperative_boss(&mut self, frame_round: i64) -> io::Result<()> {
        let target = self
            .catch_up
            .take()
            .filter(|(round, _)| *round == frame_round)
            .map_or(self.next_step, |(_, step)| step.max(self.next_step));
        let mut updated = self.ticket.command(self.state, "tick", json!({
            "observer":self.snapshot["observer"], "frameSequence":target, "frameRound":frame_round,
            "catchUp":target > self.next_step,
        })).await?;
        self.ticket
            .send_pending_chats(self.writer, &mut updated)
            .await?;
        if updated["bossFrame"] == true {
            if self.update_boss_frame(&updated) {
                send(
                    self.writer,
                    self.ticket.project(&self.snapshot, View::PlayerStatus)?,
                )
                .await?;
            }
            return Ok(());
        }
        if self.ticket.boss_active(&updated) && updated["round"] == self.snapshot["round"] {
            send_update(self.writer, &self.ticket, &self.snapshot, &updated).await?;
            // 仅补到本次已发布帧之前。动作历史可能含下一帧的排队操作。
            if target > self.next_step {
                send_history(self.writer, &updated, self.next_step, target).await?;
                self.next_step = target;
            }
        }
        self.snapshot = updated;
        Ok(())
    }

    fn update_boss_frame(&mut self, updated: &Value) -> bool {
        let actions = &updated["actions"];
        if actions
            .as_array()
            .is_some_and(|actions| !actions.is_empty())
        {
            self.snapshot["boss"]["history"][self.next_step.to_string()] = actions.clone();
        }
        self.snapshot["boss"]["lastSavedStep"] = updated["lastSavedStep"].clone();
        let mut changed = self.ticket.update_connections(&mut self.snapshot);
        for (i, player) in list(&updated["players"]).enumerate() {
            for field in ["bossDamage", "finished"] {
                if self.snapshot["seats"][i][field] != player[field] {
                    self.snapshot["seats"][i][field] = player[field].clone();
                    changed = true;
                }
            }
        }
        changed
    }

    async fn advance_solo_boss(&mut self, frame_round: i64) -> io::Result<()> {
        let reduce_time = number(&self.snapshot["current"], "bossReduceSeconds");
        let elapsed_ms = i64::from(self.next_step) * BOSS_STEP_MS as i64;
        if reduce_time > 0
            && elapsed_ms >= reduce_time * 1000
            && elapsed_ms % 1000 == 0
            && i64::from(self.next_step) >= number(&self.snapshot["boss"], "lastSavedStep")
        {
            self.snapshot = self
                .ticket
                .command(
                    self.state,
                    "bossAdvance",
                    json!({
                        "step":self.next_step, "frameRound":frame_round,
                    }),
                )
                .await?;
        }
        Ok(())
    }
}
