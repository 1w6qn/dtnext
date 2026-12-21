use crate::*;
impl ShardWorker {
    pub(super) fn building_sync(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(reply) = player.settled_building_reply(ts, accept_gzip) {
            return Ok(reply);
        }
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, ts, persist::OP_BUILDING_ELAPSED_RECYCLE, |staged, _| {
            let version = staged.player.version();
            dtnext_rules::construction::repair_empty_training_room(&mut staged.player)?;
            let advanced = dtnext_rules::building_timeline::tick_elapsed(
                &mut staged.player,
                resources.building_tick(),
                ts,
                dtnext_rules::building_timeline::CURRENT_VERSION,
            ).map_err(anyhow_to_shard)?;
            dtnext_rules::clue::refresh_received_clue_day(&mut staged.player, ts)?;
            let settled = !advanced && staged.player.version() == version;
            Ok(staged.building_sync_response(ts, accept_gzip, settled))
        })
    }

    pub(super) fn commit_building_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &crate::resources::ShardResources) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, op, |player, _| action(player, &resources))
    }

    pub(super) fn workshop_synthesis(
        &mut self,
        uid: &str,
        now: i64,
        formula_id: &str,
        times: i64,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let package = resources.package.as_deref()
            .ok_or_else(|| ShardError::unavailable("加工站配方需要内容包"))?;
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq += 1;
                self.synthesis_seq
            }
        };
        let seed = dtnext_rules::synthesis_seed(uid, seq, now, formula_id, times);
        self.commit_event_request(uid, now, persist::OP_WORKSHOP_SYNTHESIS, |staged, _| {
            let mut rng = dtnext_rules::SeededRng::new(seed);
            let outcome = building::apply_workshop(
                &mut staged.player,
                &resources,
                package,
                now,
                formula_id,
                times,
                &mut rng,
            )?;
            staged.workshop_synthesis_reply(&outcome)
        })
    }
}
