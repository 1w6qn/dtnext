use super::*;

impl Run {
    pub(super) fn pause(&mut self, data: &AutoChessData, now: i64) -> RuleResult<Outcome> {
        match self.phase {
            Phase::Preparation => {
                if data.is_legacy() {
                    let timeout = int(&data.shared["constData"], "singleReconnectTime");
                    RuleError::reject_if(timeout <= 0, "该卫戍协议赛季不可暂离")?;
                    self.legacy_reconnect_until = Some(now.saturating_add(timeout));
                }
                self.pause_remaining = if self.deadline == 0 {
                    -1
                } else {
                    self.deadline.saturating_sub(now).max(0)
                };
                self.deadline = 0;
            }
            Phase::SpecialPreparation
                if self.is_regulation() && self.mode_id.starts_with("mode_single_") =>
            {
                let special = self
                    .special_preparation
                    .as_mut()
                    .filter(|special| !special.is_coop_selection && special.curr_queue_index == 0)
                    .or_bad_request("没有待选择的卫戍协议机变")?;
                // 规程单人机变没有倒计时，恢复时须保留原有选项。
                special.fin_ts = 0;
                self.pause_remaining = -1;
                self.deadline = 0;
                self.paused_preparation_phase = Some(Phase::SpecialPreparation);
            }
            Phase::Battle if self.solo_battle_start.is_some() => {
                let start = self
                    .solo_battle_start
                    .as_mut()
                    .expect("checked solo battle start");
                self.hp = start.hp;
                self.economy.bonds.clone_from(&start.bonds);
                if let Some(peaks) = start.bond_peaks.take() {
                    self.economy.bond_peaks = peaks;
                }
                self.effects.reset_battle_bond_receipts();
                self.boss = None;
                self.deadline = 0;
            }
            Phase::Paused if self.is_regulation() => return Ok(Outcome::Unchanged),
            _ => return Err(invalid_action()),
        }
        self.phase = Phase::Paused;
        self.resume_check = Some(ResumeCheck {
            round: self.round,
            fingerprint: self.resume_fingerprint()?,
            unchanged: None,
        });
        Ok(Outcome::Changed(None))
    }

    pub(super) fn resume(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        now: i64,
    ) -> RuleResult<Outcome> {
        match self.phase {
            Phase::Paused if self.solo_battle_start.is_some() => {
                start_combat(self, season, now)?;
            }
            Phase::Paused if self.legacy_reconnect_until.is_none_or(|end| now < end) => {
                self.legacy_reconnect_until = None;
                self.deadline = if self.pause_remaining < 0 {
                    0
                } else {
                    now.saturating_add(self.pause_remaining)
                };
                // 旧存档未记录休整相位，默认恢复到常规休整。客户端会将机变相位映射为重新进入状态。
                self.phase = self
                    .paused_preparation_phase
                    .take()
                    .unwrap_or(Phase::Preparation);
            }
            Phase::Preparation | Phase::SpecialPreparation | Phase::Battle
                if !data.is_legacy()
                    && self.is_regulation()
                    && self.mode_id.starts_with("mode_single_")
                    && self.resume_check.as_ref().is_some_and(|check| {
                        check.round == self.round && check.unchanged.is_some()
                    }) =>
            {
                // 其他连接可能已恢复本回合，须返回持久化结果，不能复用暂停缓存。
                return Ok(Outcome::Unchanged);
            }
            _ => return Err(invalid_action()),
        }
        if self.resume_check.is_some() {
            let check = self.resume_fingerprint()?;
            if let Some(receipt) = &mut self.resume_check {
                receipt.unchanged =
                    Some(receipt.round == self.round && receipt.fingerprint == check);
            }
        }
        Ok(Outcome::Changed(None))
    }
}
