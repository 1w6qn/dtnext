use crate::*;
impl ShardWorker {
    pub(super) fn building_sync(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(reply) = player.settled_building_reply(ts, accept_gzip) {
            return Ok(reply);
        }
        let resources = self.resources.clone();
        self.request(uid, ts, persist::OP_BUILDING_ELAPSED_RECYCLE).commit_action(|staged, _| {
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
        let seed = dtnext_rules::synthesis_seed(uid, self.next_write_seq(), now, formula_id, times);
        self.request(uid, now, persist::OP_WORKSHOP_SYNTHESIS).commit_events(|staged, _| {
            let mut rng = dtnext_rules::SeededRng::new(seed);
            let outcome = dtnext_rules::workshop::synthesize(
                &mut staged.player,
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
