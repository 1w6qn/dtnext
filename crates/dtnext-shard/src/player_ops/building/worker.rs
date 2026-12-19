use crate::*;
use crate::persist::{
    OP_ADD_PRESET_QUEUE, OP_ASSIGN_CHAR, OP_BATCH_CHANGE_WORK_CHAR, OP_BATCH_REST_CHAR,
    OP_BUILD_ROOM, OP_BUY_LABOR, OP_CHANGE_BGM, OP_CHANGE_DIY_SOLUTION, OP_CHANGE_PRESET_NAME,
    OP_CLEAR_CONSTRUCTION_SLOT, OP_CLUE, OP_COMPLETE_UPGRADE_ROOM,
    OP_COMPLETE_UPGRADE_SPECIALIZATION, OP_CONFIRM_PRIVATE_DORM_INTIMACY, OP_DEGRADE_ROOM,
    OP_DELETE_PRESET_QUEUE, OP_EDIT_LOCK_QUEUE, OP_EDIT_PRESET_QUEUE, OP_GAIN_ALL_INTIMACY,
    OP_GAIN_ASSIST_INTIMACY, OP_GAIN_INTIMACY, OP_SAVE_DIY_PRESET_SOLUTION, OP_SET_BUILDING_ASSIST,
    OP_SET_PRIVATE_DORM_OWNER, OP_UPGRADE_DIY_LEVEL, OP_UPGRADE_ROOM, OP_UPGRADE_SPECIALIZATION,
    OP_USE_ITEM, OP_USE_ONE_PRESET_QUEUE, OP_WORKSHOP_DECOMPOSITION, OP_WORKSHOP_SYNTHESIS,
};

impl ShardWorker {
    pub(super) fn building_sync(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(reply) = player.settled_building_reply(ts, accept_gzip) {
            return Ok(reply);
        }
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, ts, persist::OP_BUILDING_ELAPSED_RECYCLE, |staged, package| {
            let version = staged.player.version();
            dtnext_rules::construction::repair_empty_training_room(&mut staged.player)?;
            let advanced = building::tick_elapsed(&mut staged.player, building::BuildingTickResources {
                formulas: &resources.manufact_formulas, constants: &resources.building_constants,
                trading: &resources.trading, clue: &resources.clue, package,
            }, ts, dtnext_rules::building_timeline::CURRENT_VERSION).map_err(anyhow_to_shard)?;
            dtnext_rules::clue::refresh_received_clue_day(&mut staged.player, ts)?;
            let settled = !advanced && staged.player.version() == version;
            Ok(staged.building_sync_response(ts, accept_gzip, settled))
        })
    }

    pub(super) fn settle_recycle_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_ids: &[String],
    ) -> ShardResult {
        self.commit_recycle_request(
            uid,
            now,
            persist::OP_SETTLE_RECYCLE_ROOM,
            |player, package| player.settle_recycle_room_response(package, now, room_slot_ids),
        )
    }

    pub(super) fn boost_recycle_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        costs: &[dtnext_rules::grant::RewardBundle],
    ) -> ShardResult {
        self.commit_recycle_request(
            uid,
            now,
            persist::OP_BOOST_RECYCLE_ROOM,
            |player, package| player.boost_recycle_room_response(package, now, room_slot_id, costs),
        )
    }

    pub(crate) fn settle_manufacture(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_ids: &[String],
        supplement: i64,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::SettleManufacture { room_slot_ids: room_slot_ids.into(), supplement })
    }

    pub(crate) fn assign_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_ASSIGN_CHAR,
            None,
            |player, package| {
                player
                    .assign_char_response(now, room_slot_id, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    pub(crate) fn batch_change_work_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_BATCH_CHANGE_WORK_CHAR,
            None,
            |player, package| {
                player
                    .batch_change_work_char_response(now, room_slot_id, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    pub(crate) fn batch_rest_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_BATCH_REST_CHAR,
            None,
            |player, package| {
                player
                    .batch_rest_char_response(now, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    pub(super) fn use_one_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_USE_ONE_PRESET_QUEUE,
            None,
            |player, package| {
                player
                    .use_one_preset_queue_response(now, room_slot_id, index, package)
                    .map_err(ShardError::from)
            },
        )
    }

    pub(crate) fn add_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_ADD_PRESET_QUEUE, |player, _| { player.add_preset_queue_response(room_slot_id, char_inst_ids).map_err(ShardError::from) })
    }

    pub(crate) fn delete_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_DELETE_PRESET_QUEUE, |player, _| { player.delete_preset_queue_response(room_slot_id, index).map_err(ShardError::from) })
    }

    pub(crate) fn edit_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
        queue: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EDIT_PRESET_QUEUE, |player, _| { player.edit_preset_queue_response(room_slot_id, index, queue).map_err(ShardError::from) })
    }

    pub(crate) fn change_manufacture_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeManufactureSolution { room_slot_id, target_formula_id, solution_count })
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

    /// /building/changeBGM：验证曲库和解锁后，把变更分区写入 WAL。
    pub(crate) fn change_bgm(&mut self, uid: &str, now: i64, music_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_BGM, |player, package| player.change_bgm_response(now, music_id, package))
    }

    /// /building/setBuildingAssist：候选态先结算旧副手，再持久化实际变更分区。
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

    /// /building/buyLabor：兑换前结算已有无人机充能。
    pub(super) fn buy_labor(
        &mut self,
        uid: &str,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_building_request(uid, now, OP_BUY_LABOR, |player| {
            player.buy_labor_response(now, buy_count, cost_ap)
        })
    }

    pub(crate) fn set_private_dorm_owner(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_PRIVATE_DORM_OWNER, |p, _| p.set_private_dorm_owner_response(slot_id, char_inst_id))
    }

    pub(crate) fn clean_room_slot(&mut self, uid: &str, now: i64, room_slot_id: &str) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_CLEAR_CONSTRUCTION_SLOT,
            |player, package| player.clean_room_slot_response(now, room_slot_id, package),
        )
    }

    pub(crate) fn settle_sale(&mut self, uid: &str, now: i64, room_slot_ids: &[String]) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::SettleSale { room_slot_ids: room_slot_ids.into() })
    }

    pub(crate) fn delivery_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeliveryOrder { slot_id, order_id })
    }

    pub(super) fn delivery_batch_order(&mut self, uid: &str, now: i64, slot_list: &[String]) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeliveryBatchOrder { slot_list: slot_list.into() })
    }

    pub(crate) fn accelerate_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::AccelerateOrder { slot_id, order_id, cost })
    }

    /// 会客室请求先结算时间，再处理库存及线索板变化。
    pub(super) fn clue(&mut self, uid: &str, now: i64, op: &ClueOp) -> ShardResult {
        let clue = self.resources.clue.clone();
        self.commit_timed_building_request(uid, now, OP_CLUE, |player| {
            player.clue_response(now, op, &clue)
        })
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

    pub(super) fn get_assist_report(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.get_assist_report_response(now)
    }

    pub(super) fn get_thumbnail_url(&mut self, uid: &str, solution_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.get_thumbnail_url_response(solution_ids)
    }

    pub(crate) fn upgrade_diy_level(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_UPGRADE_DIY_LEVEL, |p, _| p.upgrade_diy_level_response(now))
    }

    pub(super) fn change_strategy(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        strategy: &str,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeStrategy { slot_id, strategy })
    }

    pub(crate) fn change_sale_solution(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        strategy: Option<&str>,
        stock_limit: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeSaleSolution { slot_id, strategy, stock_limit })
    }

    pub(crate) fn delete_order(&mut self, uid: &str, now: i64, slot_id: &str, order_id: i64) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeleteOrder { slot_id, order_id })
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

    pub(crate) fn change_preset_name(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: Option<&str>,
        name: Option<&str>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_PRESET_NAME, |p, _| p.change_preset_name_response(slot_id, name))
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

    /// /building/changeDiySolution：普通宿舍氛围变化时先结算旧基建时钟。
    pub(super) fn change_diy_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        solution: &serde_json::Value,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_timed_building_request(
            uid,
            now,
            OP_CHANGE_DIY_SOLUTION,
            |player| player.change_diy_solution_response(now, room_slot_id, solution, &furniture),
        )
    }

    pub(crate) fn edit_lock_queue(
        &mut self,
        uid: &str,
        now: i64,
        lock_pos: Option<&serde_json::Value>,
        slot_id: Option<&str>,
        locked: Option<bool>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EDIT_LOCK_QUEUE, |p, _| p.edit_lock_queue_response(lock_pos, slot_id, locked))
    }

    pub(crate) fn accelerate_solution(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        cost: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::AccelerateSolution { slot_id, cost })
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

    pub(crate) fn complete_upgrade_specialization(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_COMPLETE_UPGRADE_SPECIALIZATION,
            |player, package| {
                player.complete_upgrade_specialization_response(now, char_inst_id, target_skill, package)
            },
        )
    }

    pub(crate) fn use_item(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        self.commit_event_request(uid, now, OP_USE_ITEM, |player, _| {
            player.use_item_response(now, item_id, inst_id, count)
        })
    }

    /// /building/workshopSynthesis：推进并合成于候选状态，种子由 WAL 序号与请求推导。
    pub(super) fn workshop_synthesis(
        &mut self,
        uid: &str,
        now: i64,
        formula_id: &str,
        times: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let Some(package) = self.resources.package.clone() else {
            // 没有内容包就没有配方表，按 no-op 返回（保持客户端交互不报错）。
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            return Ok(player.workshop_synthesis_reply(&dtnext_rules::SynthesisOutcome::default()));
        };
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq += 1;
                self.synthesis_seq
            }
        };
        let resources = self.resources.clone();
        let seed = dtnext_rules::synthesis_seed(uid, seq, now, formula_id, times);
        self.commit_event_request(uid, now, OP_WORKSHOP_SYNTHESIS, |staged, _| {
            let mut rng = dtnext_rules::SeededRng::new(seed);
            let outcome = building::apply_workshop(
                &mut staged.player,
                &resources.workshop_formulas,
                &resources.workshop_bonus,
                &resources.item_catalog,
                &resources.char_names,
                &package,
                now,
                formula_id,
                times,
                &mut rng,
                5,
            )?;
            Ok(staged.workshop_synthesis_reply(&outcome))
        })
    }
}
