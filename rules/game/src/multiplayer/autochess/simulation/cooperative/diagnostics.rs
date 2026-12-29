use super::*;

impl Room {
    fn served_release(package: Option<&Package>) -> ReleaseHint {
        package
            .and_then(|p| p.release.as_ref())
            .and_then(|release| {
                ReleaseHint::new(
                    release.client_version.as_deref(),
                    release.res_version.as_deref(),
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn expected_release(&self, package: Option<&Package>) -> ReleaseHint {
        let served = Self::served_release(package);
        let hints = || self.seats.iter().filter_map(|s| s.release_hint.as_ref());
        // 客户端版本彼此相同不能证明与服务端目录匹配。
        ReleaseHint {
            client: served
                .client
                .or_else(|| hints().find_map(|h| h.client.clone())),
            assets: served
                .assets
                .or_else(|| hints().find_map(|h| h.assets.clone())),
        }
    }

    fn seat_issues(
        &self,
        seat: &Seat,
        expected: &ReleaseHint,
        data: Option<&AutoChessData>,
    ) -> Vec<&'static str> {
        let mut issues = Vec::new();
        let run = &seat.run;
        if run.content_hash != self.template().content_hash
            || data.is_some_and(|catalog| catalog.content_hash != run.content_hash)
        {
            issues.push("内容包");
        }
        if run.activity_id != self.activity()
            || run.version_id != self.template().version_id
            || data
                .is_some_and(|catalog| catalog.season(&run.activity_id, &run.version_id).is_none())
        {
            issues.push("活动期次");
        }
        if let Some(hint) = &seat.release_hint {
            issues.extend(hint.conflicts(expected));
        }
        issues
    }

    pub(super) fn preflight(&self, package: &Package, data: &AutoChessData) -> RuleResult {
        let expected = self.expected_release(Some(package));
        for (i, seat) in self.seats.iter().enumerate() {
            let issues = self.seat_issues(seat, &expected, Some(data));
            if !issues.is_empty() {
                return Err(RuleError::bad_request(format!(
                    "卫戍协议 {} 号位{}不一致，请回到准备阶段核对版本",
                    i + 1,
                    issues.join("、")
                )));
            }
        }
        Ok(())
    }

    // 本人席位的投影也须排除身份、票据、场景标识、聊天和私有名单。
    pub fn player_diagnostics(
        &self,
        uid: &str,
        package: Option<&Package>,
        data: Option<&AutoChessData>,
        now: i64,
    ) -> Option<Value> {
        let own = self.index(uid).ok()?;
        let served = Self::served_release(package);
        let expected = self.expected_release(package);
        let seats = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, seat)| {
                let build = seat.release_hint.as_ref();
                json!({
                    "number":i + 1, "mine":i == own, "leader":self.owner_uid == seat.run.uid,
                    "ready":seat.ready, "settled":seat.settled, "round":seat.run.round,
                    "clientObserved":build.is_some_and(|h| h.client.is_some()),
                    "assetsObserved":build.is_some_and(|h| h.assets.is_some()),
                    "issues":self.seat_issues(seat, &expected, data),
                })
            })
            .collect::<Vec<_>>();
        let own_run = &self.seats[own].run;
        let season = data.and_then(|d| d.season(self.activity(), &own_run.version_id));
        let mode = season.map(|s| &s["modeDataDict"][self.mode()]);
        let bans = mode
            .and_then(|m| m["inactiveBondIdList"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(64)
            .map(|id| super::super::super::save_inspection::bond_name(data, id))
            .collect::<Vec<_>>();
        let team = self
            .seats
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != own)
            .map(|(_, s)| s.run.band_id.as_str())
            .filter(|s| !s.is_empty())
            .map(|id| {
                data.and_then(|d| d.shared["bandDataDict"][id]["bandName"].as_str())
                    .unwrap_or(id)
                    .to_owned()
            })
            .collect::<Vec<_>>();
        let disbands = self.phase.is_lobby()
            && (!matches!(self.phase, RoomPhase::Building | RoomPhase::Matching)
                || (self.owner_uid == uid && !self.auto_match)
                || self.seats.len() == 1);
        Some(json!({
            "valid":!self.disbanded && !self.is_expired(now) && !self.seats[own].settled,
            "activity":self.activity(), "version":own_run.version_id, "phase":self.phase,
            "lobby":self.phase.is_lobby(), "disbands":disbands, "hasCatalog":season.is_some(),
            "hasReleaseBaseline":served.client.is_some() && served.assets.is_some(),
            "othersAlive":teammates(&self.seats, own).next().is_some(),
            "globalBans":bans, "takenBands":team, "seats":seats,
        }))
    }

    pub fn admin_summary(&self, now: i64) -> Value {
        json!({
            "id": self.id(), "activity": self.activity(), "mode": self.mode(),
            "sceneId": self.scene_id(), "owner": self.owner_uid, "phase": self.phase,
            "revision": self.revision, "deadline": self.deadline, "expired": self.is_expired(now),
            "members": self.seats.iter().map(|seat| json!({
                "uid": seat.run.uid, "round": seat.run.round, "settled": seat.settled
            })).collect::<Vec<_>>(),
        })
    }

    /// Operational cancellation, not a settlement. No player state or rewards are written.
    pub fn admin_close(&mut self, allow_active: bool, now: i64) -> bool {
        if !allow_active
            && !self.is_expired(now)
            && !matches!(self.phase, RoomPhase::Building | RoomPhase::Matching)
        {
            return false;
        }
        self.disbanded = true;
        self.changed();
        true
    }
}
