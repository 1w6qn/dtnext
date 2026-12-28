mod worker;
mod commands;
pub use commands::*;

use crate::{anyhow_to_shard, persist, ShardReply, ShardResult, ShardWorker};
use dtnext_contract::response;
use dtnext_rules::{self as rules, construction::{self, BuildReject, UpgradeReject}, grant::RewardBundle, intimacy};
use tokio::sync::oneshot;

player_commands! {
    BuildingCommand [Ordinary] |worker, uid, now| {
        Sync { accept_gzip: bool } => building_sync(accept_gzip);
        /// 客户端根据 supplement 判断有多少房间完成了结算。
        SettleManufacture { room_slot_ids: Vec<String>, supplement: i64 } =>
            request(persist::OP_SETTLE_MANUFACTURE).commit_timed_building(|player, resources| {
                let capacity = resources.input_capacity()?;
                let timed = player.accrue_before_building_action(now)?;
                let formulas = &resources.production.formulas;
                let outcome = rules::settle_manufacture(
                    &mut player.player, player.package.as_deref(), formulas, &room_slot_ids,
                    supplement, capacity, now,
                )?;
                if timed {
                    rules::accrue::refresh_production(
                        &mut player.player, player.package.as_deref(), &room_slot_ids, now,
                    )?;
                }
                Ok(player.delta_reply(|delta|
                    response::building_settle_manufacture_body(outcome.supplemented_rooms as i64, delta)))
            });
        ChangeManufactureSolution {
            room_slot_id: String,
            target_formula_id: String,
            solution_count: i64,
        } =>
            request(persist::OP_CHANGE_MANUFACTURE_SOLUTION).commit_timed_building(|player, resources| {
                let capacity = resources.input_capacity()?;
                let package = player.package.as_deref();
                let formulas = &resources.production.formulas;
                let outcome = construction::apply_timed_change(
                    &mut player.player, package, now,
                    |state| rules::change_manufacture_solution(
                        state, package, formulas, &room_slot_id, &target_formula_id,
                        solution_count, capacity, now,
                    ),
                    |outcome| outcome.accepted,
                )?;
                if outcome.accepted && rules::accrue::building_clock(&mut player.player).is_some()
                    && !rules::trading::PRODUCTION_IDLE.enabled(&mut player.player)
                {
                    rules::accrue::refresh_production(
                        &mut player.player, player.package.as_deref(), std::slice::from_ref(&room_slot_id), now,
                    )?;
                }
                operation_info!("player::building::manufacture", room = room_slot_id.as_str(),
                    target = target_formula_id.as_str(), found = outcome.found, accepted = outcome.accepted,
                    settled = outcome.settlement.batches(), "changeManufactureSolution applied");
                Ok(player.delta_reply(response::building_change_manufacture_solution_body))
            });
        AccelerateSolution { slot_id: String, cost: Option<i64> } =>
            request(persist::OP_ACCELERATE_SOLUTION).commit_timed_building(|player, resources| {
                let unit = resources.production.reduce_time_unit
                    .ok_or_else(|| crate::ShardError::unavailable("内容包缺少制造站无人机加速参数"))?;
                if rules::labor::assist_unlocked(&mut player.player, player.package.as_deref()) {
                    let timed = player.accrue_before_building_action(now)?;
                    let formulas = &resources.production.formulas;
                    let outcome = rules::accelerate_solution(&mut player.player, formulas, &slot_id, cost, unit, now)?;
                    if timed && outcome.applied {
                        rules::accrue::refresh_production(
                            &mut player.player, player.package.as_deref(), std::slice::from_ref(&slot_id), now,
                        )?;
                    }
                    operation_info!("player::building::manufacture", slot = outcome.slot_id, applied = outcome.applied,
                        drones = outcome.drone_cost, produced = outcome.produced, remain = outcome.remain,
                        "accelerateSolution");
                }
                Ok(player.delta_reply(response::building_accelerate_solution_body))
            });
        SettleRecycleRoom { room_slot_ids: Vec<String> } =>
            request(persist::OP_SETTLE_RECYCLE_ROOM).commit_package("content package unavailable", |player, package| {
                let rewards = dtnext_rules::recycle::settle(&mut player.player, package, now, &room_slot_ids)?;
                player.json_delta_reply(&rewards, response::building_settle_recycle_room_body)
            });
        BoostRecycleRoom { room_slot_id: String, costs: Vec<RewardBundle> } =>
            request(persist::OP_BOOST_RECYCLE_ROOM).commit_package("content package unavailable", |player, package| {
                dtnext_rules::recycle::boost(&mut player.player, package, now, &room_slot_id, &costs)?;
                Ok(player.delta_reply(response::building_boost_recycle_room_body))
            });
        SettleSale { room_slot_ids: Vec<String> } =>
            request(persist::OP_SETTLE_SALE).commit_timed_building(|player, resources| {
                let trading = resources.trading()?;
                let delivered = player.deliver_trade(trading, now, &room_slot_ids, |state, package|
                    dtnext_rules::settle_sale(state, package, trading, &room_slot_ids, now))?;
                operation_info!("player::building::trading",
                    rooms = room_slot_ids.len(), orders = delivered.count(), "settleSale");
                Ok(player.delta_reply(response::building_settle_sale_body))
            });
        DeliveryOrder { slot_id: String, order_id: Option<i64> } =>
            request(persist::OP_DELIVERY_ORDER).commit_timed_building(|player, resources| {
                let delivered = player.deliver_trade(resources.trading()?, now, &[&slot_id], |state, package|
                    dtnext_rules::delivery_order(state, package, now, &slot_id, order_id))?;
                operation_info!("player::building::trading",
                    slot = slot_id.as_str(), order_id, delivered = delivered.count() > 0, "deliveryOrder");
                Ok(player.delta_reply(response::building_delivery_order_body))
            });
        DeliveryBatchOrder { slot_list: Vec<String> } =>
            request(persist::OP_DELIVERY_BATCH_ORDER).commit_timed_building(|player, resources| {
                let delivered = player.deliver_trade(resources.trading()?, now, &slot_list, |state, package|
                    dtnext_rules::delivery_batch(state, package, now, &slot_list))?;
                player.delivery_batch_reply(delivered, slot_list.len())
            });
        AccelerateOrder { slot_id: String, order_id: Option<i64>, cost: Option<i64> } =>
            request(persist::OP_ACCELERATE_ORDER).commit_timed_building(|player, resources| {
                let trading = resources.trading()?;
                if rules::labor::assist_unlocked(&mut player.player, player.package.as_deref()) {
                    if let Some(order_id) = order_id {
                        let outcome = player.edit_order(trading, now,
                            |state, package| rules::accelerate_order(state, trading, &slot_id, order_id, cost, now, package),
                            |o| o.applied,
                        )?;
                        operation_info!("player::building::trading", slot = slot_id.as_str(),
                            order_id, applied = outcome.applied, drone_cost = outcome.drone_cost, "accelerateOrder");
                    } else {
                        tracing::warn!(target: "dtnext_shard::player::building::trading",
                            slot = slot_id.as_str(), "accelerateOrder missing orderId; empty delta");
                    }
                    rules::refresh_trading_timeline(&mut player.player, trading, &[slot_id.as_str()], now)?;
                }
                // 客户端 result 恒为 0，实际变化由 delta 表达。
                Ok(player.delta_reply(response::building_accelerate_order_body))
            });
        ChangeStrategy { slot_id: String, strategy: String } =>
            request(persist::OP_CHANGE_STRATEGY).commit_timed_building(|player, resources| {
                player.accrue_before_building_action(now)?;
                let outcome = rules::trading::change_strategy_with_constants(
                    &mut player.player, resources.trading()?, &slot_id, &strategy,
                )?;
                operation_info!("player::building::trading", slot = slot_id.as_str(),
                    found = outcome.room_found, changed = outcome.changed, "changeStrategy");
                Ok(player.delta_reply(response::building_change_strategy_body))
            });
        ChangeSaleSolution {
            slot_id: String,
            strategy: Option<String>,
            stock_limit: Option<i64>,
        } =>
            request(persist::OP_CHANGE_SALE_SOLUTION).commit_timed_building(|player, resources| {
                let timed = player.accrue_before_building_action(now)?;
                let trading = resources.trading()?;
                let outcome = rules::change_sale_solution(
                    &mut player.player, trading, &slot_id, strategy.as_deref(), stock_limit,
                )?;
                if timed && outcome.changed {
                    if let Some(package) = player.package.as_deref() {
                        if rules::trading::LONG_ORDER_MOOD.enabled(&mut player.player) {
                            rules::mood::refresh_trade_solution_mood(&mut player.player, package, now)?;
                        } else {
                            rules::trading::prepare_fixed_orders(&mut player.player, package, now)?;
                        }
                    }
                    rules::refresh_trading_timeline(&mut player.player, trading, &[slot_id.as_str()], now)?;
                }
                operation_info!("player::building::trading", slot = slot_id.as_str(),
                    locked = outcome.strategy_locked, changed = outcome.changed, "changeSaleSolution");
                Ok(player.delta_reply(response::building_change_sale_solution_body))
            });
        DeleteOrder { slot_id: String, order_id: i64 } =>
            request(persist::OP_DELETE_ORDER).commit_timed_building(|player, resources| {
                let trading = resources.trading()?;
                let outcome = player.edit_order(trading, now,
                    |state, _| rules::delete_order(state, &slot_id, order_id), |o| o.removed,
                )?;
                rules::refresh_trading_timeline(&mut player.player, trading, &[slot_id.as_str()], now)?;
                operation_info!("player::building::trading", slot = slot_id.as_str(), order = order_id,
                    removed = outcome.removed, remaining = outcome.remaining, "deleteOrder");
                Ok(player.delta_reply(response::building_delete_order_body))
            });
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = matches!(&self, BuildingCommand::Sync { accept_gzip: true });
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip {
            worker.players.get(uid).and_then(|p| p.sync_gzip_slot(true, now))
        } else {
            None
        };
        crate::reply::gzip::send(reply, result, accept_gzip, slot);
    }
}

player_rules! { |now, player|
    SetPrivateDormOwner { slot_id: String, char_inst_id: Option<i64> } [commit_action OP_SET_PRIVATE_DORM_OWNER]
        |_| outcome = rules::set_private_dorm_owner(&slot_id, char_inst_id)
        log("player::building::construction", slot = slot_id.as_str(), char_inst_id, changed = outcome.changed,
            reject = ?outcome.reject, "setPrivateDormOwner") => building_set_private_dorm_owner_body;
    CleanRoomSlot(req: BuildingCleanRoomRequest) [commit_action OP_CLEAR_CONSTRUCTION_SLOT]
        |package| outcome = construction::clean_room_slot(package, now, &req.room_slot_id)
        log("player::building::construction", slot = req.room_slot_id.as_str(), cleaned = outcome.is_none(),
            reject = ?outcome, "cleanRoomSlot") => building_clean_room_slot_body(i64::from(outcome.is_some()));
    BuyLabor { buy_count: Option<i64>, cost_ap: Option<i64> } [commit_timed_building OP_BUY_LABOR]
        |_| outcome = rules::labor::buy_labor_at(player.package.as_deref(), now, buy_count, cost_ap)
        log("player::building", applied = outcome.applied, reject = ?outcome.reject, ap_spent = outcome.ap_spent,
            diamond_spent = outcome.diamond_spent, labor_gained = outcome.labor_gained,
            labor_value = outcome.labor_value, "buyLabor") => building_buy_labor_body;
    UpgradeDiyLevel(_req: BuildingUpgradeDiyLevelRequest) [commit_action OP_UPGRADE_DIY_LEVEL]
        |_| outcome = rules::upgrade_diy_level(now) map_err(anyhow_to_shard)
        log("player::building::workshop", changed = outcome.changed, event_building = outcome.event_building,
            "upgradeDiyLevel") => building_upgrade_diy_level_body;
    SaveDiyPresetSolution { payload: serde_json::Value } [commit_building OP_SAVE_DIY_PRESET_SOLUTION]
        |resources| outcome = rules::save_diy_preset_solution(&resources.furniture, &payload) map_err(anyhow_to_shard)
        log("player::building::workshop", key = outcome.key, applied = outcome.applied,
            unknown = outcome.unknown_furniture.len(), invalid = outcome.invalid, "saveDiyPresetSolution")
        => building_save_diy_preset_solution_body;
    ChangeDiySolution(req: BuildingDIYChangeDIYSolutionRequest) [commit_timed_building OP_CHANGE_DIY_SOLUTION]
        |resources| outcome = rules::diy::change_diy_solution_at(
            &resources.furniture, &req.room_slot_id, &req.solution, player.package.as_deref(), now,
        ) map_err(anyhow_to_shard)
        log("player::building::workshop", slot = outcome.slot_id, applied = outcome.applied,
            comfort = outcome.comfort, "changeDiySolution") => building_change_diy_solution_body;
    ConfirmPrivateDormIntimacy(req: BuildingPayloadConfirmPrivateDormIntimacyRequest)
        [commit_building OP_CONFIRM_PRIVATE_DORM_INTIMACY]
        |resources| outcome = rules::intimacy::consume_private_dorm_intimacy(
            player.package.as_deref(), req.char_inst_id, resources.max_favor()?,
        ) map_err(anyhow_to_shard)
        log("player::building::social", applied = outcome.applied, char = req.char_inst_id,
            favor = outcome.favor, "confirmPrivateDormIntimacy") => building_confirm_private_dorm_intimacy_body;
    /// 官服报告只展示已结束的游戏日，当日结算只累计到 cur。
    GetAssistReport(_req: BuildingGetAssistReportRequest) [commit_building OP_GET_ASSIST_REPORT]
        |resources| reports = rules::building_report::assist_report_read(now, resources.max_favor)
        => building_get_assist_report_body[reports];
}

// 建造和升级回调都把非零 result 视作无人机同步失败。
const LABOR_SYNC_FAILED_RESULT: &[u8] = b"1";
const CONSTRUCTION_LOG: &str = "dtnext_shard::player::building::construction";

player_operation! { |uid, now|
    BuildRoom { room_slot_id: String, room_id: String } [Ordinary] =>
        request(persist::OP_BUILD_ROOM).commit_action(|player, package| {
            let outcome = build_room(player, package, now, &room_slot_id, &room_id)?;
            if let Some(reject) = &outcome.reject {
                tracing::warn!(target: CONSTRUCTION_LOG, slot = room_slot_id.as_str(), room = room_id.as_str(),
                    ?reject, "buildRoom rejected; returning empty delta");
            }
            let failed = matches!(&outcome.reject, Some(BuildReject::CannotAfford { id, .. }) if id == "labor");
            Ok(player.delta_reply(|delta| response::building_build_room_body(failed.then_some(LABOR_SYNC_FAILED_RESULT), delta)))
        });
    UpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        request(persist::OP_UPGRADE_ROOM).commit_building(|player, resources| {
            let outcome = upgrade_room(player, resources, now, &room_slot_id, target_level)?;
            if let Some(reject) = &outcome.reject {
                tracing::warn!(target: CONSTRUCTION_LOG, slot = room_slot_id.as_str(), target = target_level,
                    ?reject, "upgradeRoom rejected; returning empty delta");
            }
            let failed = matches!(&outcome.reject, Some(UpgradeReject::CannotAfford { id, .. }) if id == "labor");
            Ok(player.delta_reply(|delta| response::building_upgrade_room_body(failed.then_some(LABOR_SYNC_FAILED_RESULT), delta)))
        });
    CompleteUpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        request(persist::OP_COMPLETE_UPGRADE_ROOM).commit_building(|player, resources| {
            let outcome = complete_upgrade_room(player, resources, now, &room_slot_id, target_level)?;
            tracing::info!(target: CONSTRUCTION_LOG, completed = outcome.completed.len(),
                event_building = outcome.event_building, "completeUpgradeRoom applied");
            Ok(player.delta_reply(response::building_complete_upgrade_room_body))
        });
    DegradeRoom { room_slot_id: String, target_level: Option<i64> } [Ordinary] =>
        request(persist::OP_DEGRADE_ROOM).commit_building(|player, resources| {
            let (_, payback) = degrade_room(player, resources, now, &room_slot_id, target_level)?;
            player.json_delta_reply(&payback, response::building_degrade_room_body)
        });
    ChangeBgm { music_id: String } [Ordinary] =>
        request(persist::OP_CHANGE_BGM).commit_action(|player, package|
            player.change_bgm_response(now, &music_id, package));
    WorkshopSynthesis { formula_id: String, times: i64 } [Ordinary] => workshop_synthesis(&formula_id, times);
    Clue { op: ClueOp } [Ordinary] =>
        request(persist::OP_CLUE).commit_timed_building(|player, resources| {
            let clue = resources.clue.as_deref().ok_or_else(|| crate::ShardError::unavailable("内容包没有提供有效线索规则"))?;
            op.apply(player, clue, now)
        });
    GainIntimacy { char_inst_id: i64 } [Ordinary] =>
        request(persist::OP_GAIN_INTIMACY).commit_building(|player, resources| {
            let maximum = resources.max_favor()?;
            let outcome = claim_favor(player, now,
                |state, package| intimacy::consume_intimacy(state, package, char_inst_id, maximum),
                |o| o.applied, |o| o.applied.then_some(1),
            )?;
            operation_info!("player::building::social", applied = outcome.applied, char = char_inst_id,
                favor = outcome.favor, gain = outcome.gain, "gainIntimacy");
            Ok(player.delta_reply(response::building_gain_intimacy_body))
        });
    GainAllIntimacy {} [Ordinary] =>
        request(persist::OP_GAIN_ALL_INTIMACY).commit_building(|player, resources| {
            let maximum = resources.max_favor()?;
            let outcome = claim_favor(player, now,
                |state, package| intimacy::consume_all_intimacy(state, package, maximum),
                |o| o.normal > 0 || o.assist > 0 || o.private_related > 0,
                |o| Some(o.normal.saturating_add(o.assist).saturating_add(o.private_related)),
            )?;
            operation_info!("player::building::social", normal = outcome.normal, assist = outcome.assist, "gainAllIntimacy");
            let push = crate::building::assist_favor_push(outcome.full_favor_assists);
            Ok(player.delta_reply(|delta| response::building_gain_all_intimacy_body(
                outcome.normal, outcome.assist, outcome.private_related, delta, push.as_deref(),
            )))
        });
    GainAssistIntimacy { char_inst_id: i64 } [Ordinary] =>
        request(persist::OP_GAIN_ASSIST_INTIMACY).commit_building(|player, resources| {
            let maximum = resources.max_favor()?;
            let outcome = claim_favor(player, now,
                |state, package| intimacy::consume_assist_intimacy_for(state, package, char_inst_id, maximum),
                |o| o.assist > 0, |o| Some(o.assist),
            )?;
            operation_info!("player::building::social", char = char_inst_id, assist = outcome.assist, "gainAssistIntimacy");
            let push = crate::building::assist_favor_push(outcome.reached_cap.then_some(char_inst_id));
            Ok(player.delta_reply(|delta| response::building_gain_assist_intimacy_body(delta, push.as_deref())))
        });
}

player_operation! {
    GetThumbnailUrl { solution_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?.get_thumbnail_url_response(&solution_ids)
}

player_operation! { |uid, now|
    WorkshopDecomposition { furni_id: String, times: i64 } [Ordinary] =>
        request(persist::OP_WORKSHOP_DECOMPOSITION).commit_building(|player, resources|
            player.workshop_decomposition_response(&furni_id, times, &resources.furniture));
}

player_operation! {
    BuildingVisitSnapshot {} [Skip] |worker, uid, _now| {
        let player = worker.existing_social_player(uid)?;
        let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, uid);
        ShardReply::json(&snapshot)
    }
}

fn claim_favor<T>(
    player: &mut crate::PlayerWorker,
    now: i64,
    consume: impl FnOnce(&mut crate::PlayerState, Option<&crate::Package>) -> anyhow::Result<T>,
    applied: impl FnOnce(&T) -> bool,
    mission_count: impl FnOnce(&T) -> Option<i64>,
) -> ShardResult<T> {
    let package = player.package.as_deref();
    let outcome = intimacy::with_favor_claim_window(
        &mut player.player, package, now, |state| consume(state, package), applied,
    ).map_err(anyhow_to_shard)?;
    if let (Some(package), Some(count)) = (package, mission_count(&outcome)) {
        rules::mission_on_gain_intimacy(&mut player.player, package, now, count)?;
    }
    Ok(outcome)
}

pub(crate) fn build_room(
    player: &mut crate::PlayerWorker, package: Option<&crate::Package>, now: i64, slot: &str, room: &str,
) -> Result<construction::BuildRoomOutcome, rules::RuleError> {
    construction::apply_timed_change(
        &mut player.player, package, now,
        |state| rules::build_room(state, package, slot, room, now),
        |outcome| outcome.built,
    )
}

pub(crate) fn upgrade_room(
    player: &mut crate::PlayerWorker, resources: &crate::resources::BuildingTables,
    now: i64, slot: &str, target: i64,
) -> Result<construction::UpgradeOutcome, rules::RuleError> {
    change_room_level(player, resources, now, slot, false,
        |state, package| rules::upgrade_room(state, package, now, slot, target),
        |outcome| outcome.upgraded,
    )
}

pub(crate) fn complete_upgrade_room(
    player: &mut crate::PlayerWorker, resources: &crate::resources::BuildingTables,
    now: i64, slot: &str, target: i64,
) -> Result<construction::CompleteOutcome, rules::RuleError> {
    change_room_level(player, resources, now, slot, true,
        |state, package| construction::complete_upgrade_room_targeted(state, package, slot, target, now),
        |outcome| !outcome.completed.is_empty(),
    )
}

pub(crate) fn degrade_room(
    player: &mut crate::PlayerWorker, resources: &crate::resources::BuildingTables,
    now: i64, slot: &str, expected: Option<i64>,
) -> Result<(bool, Vec<rules::RewardBundle>), rules::RuleError> {
    change_room_level(player, resources, now, slot, false,
        |state, package| construction::degrade_room_with_refund(state, package, now, slot, expected),
        |outcome| outcome.0,
    )
}

fn change_room_level<T>(
    player: &mut crate::PlayerWorker,
    resources: &crate::resources::BuildingTables,
    now: i64,
    slot: &str,
    completing: bool,
    apply: impl FnOnce(&mut crate::PlayerState, Option<&crate::Package>) -> Result<T, rules::RuleError>,
    applied: impl Fn(&T) -> bool,
) -> Result<T, rules::RuleError> {
    let package = player.package.as_deref();
    construction::apply_timed_change(&mut player.player, package, now, |state| {
        let outcome = apply(state, package)?;
        if applied(&outcome) {
            rules::diy::reproject_dorm_comfort(state, &resources.furniture, package, slot)?;
            if completing && state.get_str(&["building", "roomSlots", slot, "roomId"]).as_deref() == Some("MEETING") {
                rules::initialize_friend_assist_slots(state, package)?;
            }
        }
        Ok(outcome)
    }, &applied)
}
