use super::PlayerWorker;
use crate::{ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_rules::{ManufactFormula, RuleError};
use std::collections::HashMap;

impl PlayerWorker {
    /// 客户端根据 supplement 判断有多少房间完成了结算。
    pub(crate) fn settle_manufacture_response(
        &mut self,
        ts: i64,
        room_slot_ids: &[String],
        supplement: i64,
        input_capacity: i64,
        formulas: &HashMap<String, ManufactFormula>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let timed = self.accrue_before_building_action(ts)?;
        let outcome = dtnext_rules::settle_manufacture(
            &mut self.player,
            self.package.as_deref(),
            formulas,
            room_slot_ids,
            supplement,
            input_capacity,
            ts,
        )?;
        if timed {
            self.refresh_manufacture_action(formulas, room_slot_ids, ts)?;
        }
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::settle_manufacture_body(
            outcome.supplemented_rooms as i64,
            part.as_bytes(),
        )))
    }

    fn refresh_manufacture_action(
        &mut self,
        formulas: &HashMap<String, ManufactFormula>,
        slots: &[String],
        now: i64,
    ) -> Result<(), RuleError> {
        dtnext_rules::recompute_char_scales_at(&mut self.player, self.package.as_deref(), now)?;
        if let Some(package) = self.package.as_deref()
            .filter(|_| dtnext_rules::trading::PRODUCTION_IDLE.enabled(&mut self.player))
        {
            let trading = dtnext_rules::load_trading_constants(package);
            return dtnext_rules::building_timeline::refresh_events(
                &mut self.player, formulas, &trading, now, Some(package),
            ).map_err(|error| RuleError::internal(error.to_string()));
        }
        for slot in slots {
            if let Some((next, _)) = dtnext_rules::building_timeline::tick_manufacture(&mut self.player, formulas, slot, now)
                .map_err(|error| RuleError::internal(error.to_string()))?
            {
                self.player.set_i64(&["building", "rooms", "MANUFACTURE", slot, "completeWorkTime"], next)?;
            }
        }
        Ok(())
    }

    /// 切换配方前须按原配方结算。
    pub(crate) fn change_manufacture_solution_response(
        &mut self,
        formulas: &HashMap<String, dtnext_rules::ManufactFormula>,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
        input_capacity: i64,
        ts: i64,
    ) -> std::result::Result<ShardReply, RuleError> {
        let package = self.package.as_deref();
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, ts,
            |state| dtnext_rules::change_manufacture_solution(
                state, package, formulas, room_slot_id, target_formula_id, solution_count, input_capacity, ts,
            ),
            |outcome| outcome.accepted,
        )?;
        if outcome.accepted && dtnext_rules::accrue::building_clock(&mut self.player).is_some()
            && !dtnext_rules::trading::PRODUCTION_IDLE.enabled(&mut self.player)
        {
            self.refresh_manufacture_action(formulas, &[room_slot_id.to_owned()], ts)?;
        }
        tracing::info!(
            room = room_slot_id,
            target = target_formula_id,
            found = outcome.found,
            accepted = outcome.accepted,
            settled = outcome.settlement.batches(),
            "changeManufactureSolution applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::change_manufacture_solution_body(
            false,
            part.as_bytes(),
        )))
    }

    pub(crate) fn accelerate_solution_response(
        &mut self,
        now: i64,
        slot_id: &str,
        cost: Option<i64>,
        formulas: &HashMap<String, ManufactFormula>,
        reduce_time_unit: i64,
    ) -> ShardResult {
        if !dtnext_rules::labor::assist_unlocked(&mut self.player, self.package.as_deref()) {
            return Ok(self.delta_reply(response::accelerate_solution_body));
        }
        let timed = self.accrue_before_building_action(now)?;
        let outcome = dtnext_rules::accelerate_solution(&mut self.player, formulas, slot_id, cost, reduce_time_unit, now)?;
        if timed && outcome.applied {
            self.refresh_manufacture_action(formulas, &[slot_id.to_owned()], now)?;
        }
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            drones = outcome.drone_cost,
            produced = outcome.produced,
            remain = outcome.remain,
            "accelerateSolution"
        );
        Ok(self.delta_reply(response::accelerate_solution_body))
    }
}
