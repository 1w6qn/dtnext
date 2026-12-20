use crate::*;
use crate::persist::{
    OP_BUILD_ROOM, OP_CLEAR_CONSTRUCTION_SLOT, OP_COMPLETE_UPGRADE_ROOM,
    OP_CONFIRM_PRIVATE_DORM_INTIMACY, OP_DEGRADE_ROOM, OP_GAIN_ALL_INTIMACY,
    OP_GAIN_ASSIST_INTIMACY, OP_GAIN_INTIMACY, OP_SAVE_DIY_PRESET_SOLUTION,
    OP_SET_BUILDING_ASSIST, OP_UPGRADE_ROOM, OP_UPGRADE_SPECIALIZATION,
    OP_WORKSHOP_DECOMPOSITION, OP_WORKSHOP_SYNTHESIS,
};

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

    pub(crate) fn build_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BUILD_ROOM, |player, package| {
            player.build_room_response(now, room_slot_id, room_id, package).map_err(ShardError::from)
        })
    }

    pub(crate) fn upgrade_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_user_request_checked(uid, now, OP_UPGRADE_ROOM, |player, package| {
            player.upgrade_room_response(now, room_slot_id, target_level, package, &furniture).map_err(ShardError::from)
        })
    }

    pub(crate) fn complete_upgrade_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_user_request_checked(uid, now, OP_COMPLETE_UPGRADE_ROOM, |player, package| {
            player.complete_upgrade_room_response(now, room_slot_id, target_level, package, &furniture).map_err(ShardError::from)
        })
    }

    pub(crate) fn degrade_room(&mut self, uid: &str, now: i64, room_slot_id: &str, target_level: Option<i64>) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_user_request_checked(uid, now, OP_DEGRADE_ROOM, |player, package| {
            player.degrade_room_response(now, room_slot_id, target_level, package, &furniture)
        })
    }

    pub(super) fn set_building_assist(
        &mut self,
        uid: &str,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let constants = self.resources.building_constants;
        self.commit_user_request_checked(uid, now, OP_SET_BUILDING_ASSIST, |player, package| {
            player.set_building_assist_response(package, &constants, now, slot_type, char_inst_id)
        })
    }

    pub(crate) fn clean_room_slot(&mut self, uid: &str, now: i64, room_slot_id: &str) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_CLEAR_CONSTRUCTION_SLOT,
            |player, package| player.clean_room_slot_response(now, room_slot_id, package),
        )
    }

    pub(super) fn gain_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        let basic = self.resources.max_favor;
        self.commit_user_request_checked(uid, now, OP_GAIN_INTIMACY, |p, _| p.gain_intimacy_response(now, basic, char_inst_id))
    }

    pub(super) fn gain_all_intimacy(&mut self, uid: &str, now: i64) -> ShardResult {
        let max_favor = self.resources.max_favor;
        self.commit_user_request_checked(
            uid, now, OP_GAIN_ALL_INTIMACY,
            |player, _| player.gain_all_intimacy_response(now, max_favor),
        )
    }

    pub(super) fn gain_assist_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        let max_favor = self.resources.max_favor;
        self.commit_user_request_checked(
            uid, now, OP_GAIN_ASSIST_INTIMACY,
            |player, _| player.gain_assist_intimacy_response(now, max_favor, char_inst_id),
        )
    }

    pub(super) fn confirm_private_dorm_intimacy(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let max_favor = self.resources.max_favor;
        self.commit_user_request_checked(uid, now, OP_CONFIRM_PRIVATE_DORM_INTIMACY, |p, _| p.confirm_private_dorm_intimacy_response(char_inst_id, max_favor))
    }

    pub(super) fn workshop_decomposition(
        &mut self,
        uid: &str,
        now: i64,
        furni_id: &str,
        times: i64,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_user_request_checked(uid, now, OP_WORKSHOP_DECOMPOSITION, |p, _| p.workshop_decomposition_response(furni_id, times, &furniture))
    }

    pub(crate) fn save_diy_preset_solution(
        &mut self,
        uid: &str,
        now: i64,
        payload: &serde_json::Value,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_user_request_checked(uid, now, OP_SAVE_DIY_PRESET_SOLUTION, |p, _| p.save_diy_preset_solution_response(payload, &furniture))
    }

    pub(crate) fn upgrade_specialization(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
    ) -> ShardResult {
        let instant = self.specialization_time_zero;
        self.commit_user_request_checked(
            uid,
            now,
            OP_UPGRADE_SPECIALIZATION,
            |player, package| {
                player.upgrade_specialization_response(
                    now,
                    char_inst_id,
                    skill_index,
                    target_level,
                    instant,
                    package,
                )
            },
        )
    }

    pub(super) fn workshop_synthesis(
        &mut self,
        uid: &str,
        now: i64,
        formula_id: &str,
        times: i64,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let Some(package) = resources.package.as_deref() else {
            return Ok(player.workshop_synthesis_reply(&dtnext_rules::SynthesisOutcome::default()));
        };
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq += 1;
                self.synthesis_seq
            }
        };
        let seed = dtnext_rules::synthesis_seed(uid, seq, now, formula_id, times);
        self.commit_event_request(uid, now, OP_WORKSHOP_SYNTHESIS, |staged, _| {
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
            Ok(staged.workshop_synthesis_reply(&outcome))
        })
    }
}
