mod commands;
pub use commands::*;

use crate::{ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};

impl Operation for Rlv2Command {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        worker.enable_rlv2_hope_pricing(uid, now)?;
        match self {
            Rlv2Command::CreateGame {
                theme,
                mode,
                mode_grade,
                predefined_id,
                activity_id,
            } => worker.rlv2_create_game(
                uid,
                now,
                &theme,
                &mode,
                mode_grade,
                predefined_id.as_deref(),
                activity_id.as_deref(),
            ),
            Rlv2Command::ChooseInitialRelic { select } => {
                worker.rlv2_choose_initial_relic(uid, now, &select)
            }
            Rlv2Command::ChooseInitialRecruitSet { select } => {
                worker.rlv2_choose_initial_recruit_set(uid, now, &select)
            }
            Rlv2Command::GiveUpGame => worker.rlv2_give_up_game(uid, now),
            Rlv2Command::FinishEvent => worker.rlv2_finish_event(uid, now),
            Rlv2Command::ConfirmPredict => worker.rlv2_confirm_predict(uid, now),
            Rlv2Command::UseTotem {
                totem_index,
                node_index,
            } => worker.rlv2_use_totem(uid, now, &totem_index, &node_index),
            Rlv2Command::MoveAndBattleStart {
                to,
                stage_id,
                squad,
            } => {
                if to.is_null() {
                    worker.rlv2_start_queued_battle(
                        uid, now, stage_id.as_deref().unwrap_or_default(), &squad,
                    )
                } else {
                    worker.rlv2_move_and_battle_start(uid, now, &to, &squad)
                }
            }
            Rlv2Command::BattleFinish { data, sky_snapshot } => worker.rlv2_battle_finish(uid, now, &data, sky_snapshot.as_deref()),
            Rlv2Command::ChooseBattleReward { index, sub } => {
                worker.rlv2_choose_battle_reward(uid, now, index, sub)
            }
            Rlv2Command::FinishBattleReward => worker.rlv2_finish_battle_reward(uid, now),
            Rlv2Command::MoveTo { to } => worker.rlv2_move_to(uid, now, &to),
            Rlv2Command::SelectChoice { choice } => worker.rlv2_select_choice(uid, now, &choice),
            Rlv2Command::ActiveRecruitTicket { id } => worker.rlv2_active_recruit_ticket(uid, now, &id),
            Rlv2Command::RecruitChar {
                ticket_index,
                option_id,
            } => worker.rlv2_recruit_char(uid, now, &ticket_index, &option_id),
            Rlv2Command::CloseRecruitTicket { id } => worker.rlv2_close_recruit_ticket(uid, now, &id),
            Rlv2Command::GetTicketAssistList {
                ticket_index,
                profession,
                assist_list,
            } => worker.rlv2_get_ticket_assist_list(
                uid,
                now,
                &ticket_index,
                &profession,
                &assist_list,
            ),
            Rlv2Command::RecruitAssistChar {
                ticket_index,
                profession,
                assist_uid,
                assist_char_id,
            } => worker.rlv2_recruit_assist_char(
                uid,
                now,
                &ticket_index,
                &profession,
                &assist_uid,
                &assist_char_id,
            ),
            Rlv2Command::StashRecruitTicket { index } => {
                worker.rlv2_stash_recruit_ticket(uid, now, &index)
            }
            Rlv2Command::UseStashedTicket { id } => worker.rlv2_use_stashed_ticket(uid, now, &id),
            Rlv2Command::DiceChoice { choice } => worker.rlv2_dice_choice(uid, now, &choice),
            Rlv2Command::GameSettle => worker.rlv2_game_settle(uid, now),
            Rlv2Command::ShopAction {
                buy,
                recycle,
                leave,
            } => worker.rlv2_shop_action(uid, now, &buy, &recycle, leave),
            Rlv2Command::RefreshShop => worker.rlv2_refresh_shop(uid, now),
            Rlv2Command::BankPut => worker.rlv2_bank_put(uid, now),
            Rlv2Command::BankWithdraw { count } => worker.rlv2_bank_withdraw(uid, now, count),
            Rlv2Command::ConfirmTraderReturn => worker.rlv2_confirm_trader_return(uid, now),
            Rlv2Command::ShopBattleStart => worker.rlv2_shop_battle_start(uid, now),
            Rlv2Command::ReadEndingChange => worker.rlv2_read_ending_change(uid, now),
            Rlv2Command::NodeMission(action) => worker.rlv2_node_mission(uid, now, action),
            Rlv2Command::SetPinned { id } => worker.rlv2_set_pinned(uid, now, id.as_deref()),
            Rlv2Command::ChooseInitialExploreTool { select } => {
                worker.rlv2_choose_initial_explore_tool(uid, now, &select)
            }
            Rlv2Command::ConfirmZoneReward { item_type } => {
                worker.rlv2_confirm_zone_reward(uid, now, &item_type)
            }
            Rlv2Command::RerollNode { node_index } => worker.rlv2_reroll_node(uid, now, &node_index),
            Rlv2Command::Copper(command) => worker.rlv2_copper(uid, now, command),
            Rlv2Command::Sarkaz(command) => worker.rlv2_sarkaz_request(uid, now, command),
            Rlv2Command::ExpeditionChoice { choice, leave } =>
                worker.rlv2_expedition_choice(uid, now, choice.as_deref(), leave),
            Rlv2Command::ConfirmExpeditionReturn => worker.rlv2_confirm_expedition_return(uid, now),
            Rlv2Command::ScrapChangeVehicle { inst_id } => {
                worker.rlv2_scrap_change_vehicle(uid, now, inst_id.as_deref())
            }
            Rlv2Command::ScrapDiscard { inst_id } => worker.rlv2_scrap_discard(uid, now, &inst_id),
            Rlv2Command::ScrapIdentify { count } => worker.rlv2_scrap_identify(uid, now, count),
            Rlv2Command::ScrapSacrificeChoice { choice, leave } => {
                worker.rlv2_scrap_sacrifice_choice(uid, now, choice.as_deref(), leave)
            }
            Rlv2Command::UnlockBuff { theme, buff } => worker.rlv2_unlock_buff(uid, now, &theme, &buff),
            Rlv2Command::RefreshMonthMission { theme, index } => worker.rlv2_refresh_month_mission(uid, now, &theme, index),
            Rlv2Command::ClaimSamples { theme, rewards } => worker.rlv2_claim_samples(uid, now, &theme, &rewards),
            Rlv2Command::PurchaseLevels { theme, reward, cost } => worker.rlv2_purchase_levels(uid, now, &theme, &reward, cost),
            Rlv2Command::LeaveSpecialZone => worker.rlv2_leave_special_zone(uid, now),
            Rlv2Command::GridZoneMoveTo { route } => {
                worker.rlv2_grid_zone_move_to(uid, now, &route)
            }
            Rlv2Command::GridZoneMoveAndBattleStart {
                route,
                stage_id,
                squad,
            } => worker.rlv2_grid_zone_move_and_battle_start(
                uid, now, &route, &stage_id, &squad,
            ),
            Rlv2Command::GridZoneEmptyStep => worker.rlv2_grid_zone_empty_step(uid, now),
            Rlv2Command::GridZoneReadStepZero => worker.rlv2_grid_zone_read_step_zero(uid, now),
        }
    }
}
