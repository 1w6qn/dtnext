use crate::persist::*;
use crate::rlv2::rlv2_optional_push_bytes;
use crate::{ShardError, ShardReply};
use dtnext_contract::response;
use dtnext_rules::rlv2::{self as rogue, context as rogue_context};
use dtnext_rules::rlv2::inspection::{Action, Observation};
use serde_json::to_vec;

pub use dtnext_rules::rlv2::NodeMissionAction;

player_commands! {
    Rlv2Command [Ordinary] |worker, uid, now|
    prepare {
        worker.enable_rlv2_hope_pricing(uid, now)?;
    }
    {
        Copper(command: dtnext_rules::rlv2::CopperCommand) => rlv2_copper(command);
        NodeMission(action: NodeMissionAction) =>
            commit_user_request_checked(OP_RLV2_NODE_MISSION, |worker, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
                rogue::node_mission(&mut worker.player, package, now, action)?;
                Ok(worker.delta_reply(response::rlv2_node_mission_confirm_body))
            });
        ExpeditionChoice { choice: Option<String>, leave: bool } =>
            rlv2_expedition_choice(choice.as_deref(), leave);
        ConfirmExpeditionReturn => rlv2_confirm_expedition_return();
        CreateGame {
            theme: String,
            mode: String,
            mode_grade: i64,
            predefined_id: Option<String>,
            activity_id: Option<String>,
        } => rlv2_create_game(&theme, &mode, mode_grade, predefined_id.as_deref(), activity_id.as_deref());
        ChooseInitialRelic { select: String } =>
            commit_observed_exploration(OP_RLV2_CHOOSE_INITIAL_RELIC, Action::Band, None, |player, package| {
                let before = player.player.version();
                let pushes = rogue::choose_initial_relic(
                    &mut player.player, &rogue_context(package), now, &select,
                )?;
                let pushes = rlv2_optional_push_bytes(&pushes)?;
                let changed = player.player.version() != before;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_choose_initial_relic_body(
                    pushes.as_deref(), part.as_bytes(),
                ))))
            });
        ChooseInitialRecruitSet { select: String } =>
            commit_observed_exploration(OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET, Action::RecruitSet, Some(&select), |player, package| {
                let before = player.player.version();
                rogue::choose_initial_recruit_set(&mut player.player, package, now, &select)?;
                let changed = player.player.version() != before;
                Ok((changed, player.delta_reply(response::rlv2_choose_initial_recruit_set_body)))
            });
        /// 无对局时可以直接放弃。
        GiveUpGame =>
            commit_observed_exploration(OP_RLV2_GIVE_UP_GAME, Action::Leave, None, |player, package| {
                let outcome = rogue::give_up_game(&mut player.player, package, now)?;
                let changed = matches!(outcome, rogue::GiveUpOutcome::Cleared);
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_give_up_game_body(b"\"ok\"", part.as_bytes()))))
            });
        FinishEvent =>
            commit_observed_exploration(OP_RLV2_FINISH_EVENT, Action::Event, None, |player, package| {
                let version = player.player.version();
                let pushes = rogue::finish_event(&mut player.player, &rogue_context(package), now)?;
                let changed = player.player.version() != version;
                let push_bytes = rlv2_optional_push_bytes(&pushes)?;
                let part = player.take_delta_part();
                Ok((
                    changed,
                    ShardReply::plain(response::rlv2_finish_event_body(
                        push_bytes.as_deref(),
                        part.as_bytes(),
                    )),
                ))
            });
        ConfirmPredict =>
            commit_user_request_checked(OP_RLV2_CONFIRM_PREDICT, |player, _| {
                rogue::confirm_predict(&mut player.player)?;
                operation_info!("rlv2", "rlv2 confirmPredict");
                Ok(player.delta_reply(response::rlv2_confirm_predict_body))
            });
        UseTotem { totem_index: Vec<String>, node_index: Vec<String> } =>
            commit_user_request_checked(OP_RLV2_USE_TOTEM, |player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
                let outcome = rogue::use_totem(
                    &mut player.player, package, now, &totem_index, &node_index,
                )?;
                let pushes = rlv2_optional_push_bytes(&outcome.pushes)?;
                let targets = to_vec(&outcome.targets)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_use_totem_body(
                    &targets, part.as_bytes(), pushes.as_deref(),
                )))
            });
        MoveAndBattleStart {
            to: serde_json::Value,
            stage_id: Option<String>,
            squad: serde_json::Value,
        } => rlv2_move_and_battle_start(&to, stage_id.as_deref(), &squad);
        BattleFinish { data: String, sky_snapshot: Option<String> } =>
            rlv2_battle_finish(&data, sky_snapshot.as_deref());
        ChooseBattleReward { index: i64, sub: i64 } =>
            commit_observed_exploration(OP_RLV2_CHOOSE_BATTLE_REWARD, Action::Reward, None, |player, package| {
                let (changed, pushes) = rogue::choose_battle_reward(
                    &mut player.player, &rogue_context(package), now, index, sub,
                )?;
                operation_info!("rlv2", index, sub, "rlv2 chooseBattleReward");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_choose_battle_reward_body(
                    &to_vec(&pushes)?, part.as_bytes(),
                ))))
            });
        FinishBattleReward =>
            commit_observed_exploration(OP_RLV2_FINISH_BATTLE_REWARD, Action::Event, None, |player, package| {
                let version = player.player.version();
                let pushes = rogue::finish_battle_reward(&mut player.player, &rogue_context(package), now)?;
                let changed = player.player.version() != version;
                operation_info!("rlv2", "rlv2 finishBattleReward");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_finish_battle_reward_body(
                    &to_vec(&pushes)?, part.as_bytes(),
                ))))
            });
        MoveTo { to: serde_json::Value } =>
            commit_observed_exploration(OP_RLV2_MOVE_TO, Action::Move, None, |player, package| {
                let version = player.player.version();
                rogue::move_to(&mut player.player, &rogue_context(package), now, &to)?;
                let changed = player.player.version() != version;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_move_to_body(None, part.as_bytes()))))
            });
        SelectChoice { choice: String } =>
            commit_observed_exploration(OP_RLV2_SELECT_CHOICE, Action::Branch, Some(&choice), |player, package| {
                let before = player.player.version();
                let outcome = rogue::select_choice(&mut player.player, &rogue_context(package), now, &choice)?;
                let changed = player.player.version() != before;
                let items = to_vec(&outcome.items)?;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_select_choice_body(
                    &to_vec(&outcome.push_messages)?, &items, part.as_bytes(),
                ))))
            });
        ActiveRecruitTicket { id: String } =>
            commit_rogue_request(OP_RLV2_ACTIVE_RECRUIT_TICKET, |player, package| {
                let changed = rogue::active_recruit_ticket(&mut player.player, package, now, &id)?;
                operation_info!("rlv2", id, changed, "rlv2 activeRecruitTicket");
                Ok(player.delta_reply(response::rlv2_active_recruit_ticket_body))
            });
        RecruitChar { ticket_index: String, option_id: String } =>
            commit_observed_exploration(OP_RLV2_RECRUIT_CHAR, Action::Recruit, None, |player, package| {
                let outcome = rogue::recruit_char(
                    &mut player.player, &rogue_context(package), now, &ticket_index, &option_id,
                )?;
                operation_info!("rlv2", ticket_index, option_id, changed = outcome.changed, "rlv2 recruitChar");
                let chars = to_vec(&outcome.chars)?;
                let pushes = rlv2_optional_push_bytes(&outcome.pushes)?;
                let part = player.take_delta_part();
                Ok((outcome.changed, ShardReply::plain(response::rlv2_recruit_char_body(&chars, part.as_bytes(), pushes.as_deref()))))
            });
        CloseRecruitTicket { id: String } =>
            commit_user_request_checked(OP_RLV2_CLOSE_RECRUIT_TICKET, |player, _| {
                let changed = rogue::close_recruit_ticket(&mut player.player, &id)?;
                operation_info!("rlv2", id, changed, "rlv2 closeRecruitTicket");
                Ok(player.delta_reply(response::rlv2_close_recruit_ticket_body))
            });
        GetTicketAssistList {
            ticket_index: String,
            profession: String,
            assist_list: Vec<serde_json::Value>,
        } =>
            commit_user_request_checked(OP_RLV2_GET_TICKET_ASSIST_LIST, |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::unavailable("内容包未加载，无法处理集成战略请求"))?;
                rogue::get_ticket_assist_list(
                    &mut player.player,
                    package,
                    &ticket_index,
                    &profession,
                    &assist_list,
                )?;
                Ok(player.delta_reply(response::rlv2_get_ticket_assist_list_body))
            });
        RecruitAssistChar {
            ticket_index: String,
            profession: String,
            assist_uid: String,
            assist_char_id: String,
        } =>
            commit_observed_exploration(OP_RLV2_RECRUIT_ASSIST_CHAR, Action::Assist, None, |player, package| {
                let outcome = rogue::recruit_assist_char(
                    &mut player.player, &rogue_context(package), now, &ticket_index, &profession, &assist_uid, &assist_char_id,
                )?;
                let chars = to_vec(&outcome.chars)?;
                let pushes = rlv2_optional_push_bytes(&outcome.pushes)?;
                let part = player.take_delta_part();
                Ok((outcome.changed, ShardReply::plain(response::rlv2_recruit_assist_char_body(&chars, part.as_bytes(), pushes.as_deref()))))
            });
        StashRecruitTicket { index: String } =>
            commit_rogue_request(OP_RLV2_STASH_RECRUIT_TICKET, |player, package| {
                rogue::stash_recruit_ticket(&mut player.player, package, &index)?;
                Ok(player.delta_reply(response::rlv2_stash_recruit_ticket_body))
            });
        UseStashedTicket { id: String } =>
            commit_rogue_request(OP_RLV2_USE_STASHED_TICKET, |player, package| {
                rogue::use_stashed_ticket(&mut player.player, package, now, &id)?;
                Ok(player.delta_reply(response::rlv2_use_stashed_ticket_body))
            });
        DiceChoice { choice: String } =>
            commit_observed_exploration(OP_RLV2_DICE_CHOICE, Action::Dice, Some(&choice), |player, package| {
                let pushes = rogue::dice_choice(&mut player.player, &rogue_context(package), now, &choice)?;
                let pushes = rlv2_optional_push_bytes(&pushes)?;
                operation_info!("rlv2", choice, "rlv2 diceChoice");
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_dice_choice_body(pushes.as_deref(), part.as_bytes()))))
            });
        /// 结算响应需要下发完整的 current 以及 outer 中当前主题的五个分区。
        GameSettle => rlv2_game_settle();
        /// 购买和离店请求共用本操作。
        ShopAction { buy: Vec<String>, recycle: Vec<String>, leave: bool } =>
            commit_observed_exploration(OP_RLV2_SHOP_ACTION, Action::Shop, None, |player, package| {
                let (changed, pushes) = rogue::shop_action_with_pushes(
                    &mut player.player, &rogue_context(package), now, &buy, &recycle, leave,
                )?;
                operation_info!("rlv2", buy = buy.len(), recycle = recycle.len(), leave, changed, "rlv2 shopAction");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_shop_action_body(
                    &to_vec(&pushes)?, part.as_bytes(),
                ))))
            });
        /// 商店刷新：direct 立即换货；r2 dice 模式先生成 DICE，待 LEAVE 换货。
        RefreshShop =>
            commit_rlv2_progression_request(OP_RLV2_REFRESH_SHOP, |player, package| {
                let changed = rogue::refresh_shop(&mut player.player, package, now)?;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_refresh_shop_body(None, part.as_bytes()))))
            });
        BankPut =>
            commit_rlv2_progression_request(OP_RLV2_BANK_PUT, |player, package| {
                let changed = rogue::bank_put(&mut player.player, package, now)?;
                operation_info!("rlv2", changed, "rlv2 bankPut");
                Ok((changed, player.delta_reply(response::rlv2_bank_put_body)))
            });
        /// 旧客户端可带 count，2.7.91 发送空对象。
        BankWithdraw { count: Option<i64> } =>
            commit_rlv2_progression_request(OP_RLV2_BANK_WITHDRAW, |player, package| {
                let changed = rogue::bank_withdraw(&mut player.player, package, count)?;
                operation_info!("rlv2", changed, count, "rlv2 bankWithdraw");
                Ok((changed, player.delta_reply(response::rlv2_bank_withdraw_body)))
            });
        ConfirmTraderReturn =>
            commit_rlv2_progression_request(OP_RLV2_CONFIRM_TRADER_RETURN, |player, _| {
                let changed = rogue::confirm_trader_return(&mut player.player)?;
                operation_info!("rlv2", changed, "rlv2 confirmTraderReturn");
                Ok((changed, player.delta_reply(response::rlv2_confirm_trader_return_body)))
            });
        ShopBattleStart =>
            commit_rogue_request(OP_RLV2_SHOP_BATTLE_START, |player, package| {
                let changed = rogue::shop_battle_start(&mut player.player, package, now)?;
                operation_info!("rlv2", changed, "rlv2 shopBattleStart");
                Ok(player.delta_reply(response::rlv2_shop_battle_start_body))
            });
        ReadEndingChange =>
            commit_user_request_checked(OP_RLV2_READ_ENDING_CHANGE, |player, _| {
                let changed = rogue::read_ending_change(&mut player.player)?;
                operation_info!("rlv2", changed, "rlv2 readEndingChange");
                Ok(player.delta_reply(response::rlv2_read_ending_change_body))
            });
        /// id 为空时取消置顶。
        SetPinned { id: Option<String> } =>
            commit_rogue_request(OP_RLV2_SET_PINNED, |player, package| {
                let changed = rogue::set_pinned(&mut player.player, package, id.as_deref())?;
                operation_info!("rlv2", changed, id = ?id.as_deref(), "rlv2 setPinned");
                Ok(player.delta_reply(response::rlv2_set_pinned_body))
            });
        ChooseInitialExploreTool { select: String } =>
            commit_user_request_checked(OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL, |player, _| {
                let changed = rogue::choose_initial_explore_tool(&mut player.player, now, &select)?;
                operation_info!("rlv2", changed, select, "rlv2 chooseInitialExploreTool");
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_choose_initial_explore_tool_body(None,
                    part.as_bytes(),
                )))
            });
        /// 即使只消费展示标记，客户端也需要完整的 current.player。
        ConfirmZoneReward { item_type: String } =>
            commit_user_request_checked(OP_RLV2_CONFIRM_ZONE_REWARD, |player, package| {
                let before = Observation::capture(&mut player.player);
                let changed = rogue::confirm_zone_reward(&mut player.player, &item_type)?;
                if let Some(package) = package.filter(|_| changed) {
                    before.record(&mut player.player, &package.content_hash, now, Action::Zone, Some(&item_type))?;
                }
                operation_info!("rlv2", changed, item_type, "rlv2 confirmZoneReward");
                let part = if changed {
                    player.take_delta_part_with_forced(&[&["rlv2", "current", "player"]])
                } else {
                    player.take_delta_part()
                };
                Ok(ShardReply::plain(response::rlv2_confirm_zone_reward_body(None, part.as_bytes())))
            });
        RerollNode { node_index: String } =>
            commit_rogue_request(OP_RLV2_REROLL_NODE, |player, package| {
                let changed = rogue::reroll_node(&mut player.player, package, now, &node_index)?;
                operation_info!("rlv2", changed, node_index, "rlv2 rerollNode");
                Ok(player.delta_reply(response::rlv2_reroll_node_body))
            });
        Sarkaz(command: Rlv2SarkazCommand) => rlv2_sarkaz_request(command);
        ScrapChangeVehicle { inst_id: Option<String> } =>
            commit_rlv2_scrap_request(OP_RLV2_SCRAP_CHANGE_VEHICLE, |player, package| {
                let pushes = rogue::scrap_change_vehicle(&mut player.player, package, inst_id.as_deref())?;
                player.json_delta_reply(&pushes, response::rlv2_scrap_change_vehicle_body)
            });
        ScrapDiscard { inst_id: String } =>
            commit_rlv2_progression_request(OP_RLV2_SCRAP_DISCARD, |player, package| {
                let pushes = rogue::scrap_discard(&mut player.player, &rogue_context(package), now, &inst_id)?;
                Ok((true, player.json_delta_reply(&pushes, response::rlv2_scrap_lose_scrap_body)?))
            });
        ScrapIdentify { count: i64 } =>
            commit_rlv2_scrap_request(OP_RLV2_SCRAP_IDENTIFY, |player, package| {
                let outcome = rogue::scrap_identify(&mut player.player, package, now, count)?;
                let scrap = to_vec(&outcome.scrap)?;
                let legacy = to_vec(&outcome.legacy)?;
                let pushes = to_vec(&outcome.push_messages)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_scrap_identify_body(
                    &scrap,
                    &legacy,
                    &pushes,
                    part.as_bytes(),
                )))
            });
        ScrapSacrificeChoice { choice: Option<String>, leave: bool } =>
            commit_rlv2_scrap_request(OP_RLV2_SCRAP_SACRIFICE_CHOICE, |player, package| {
                let pushes = rogue::scrap_sacrifice_choice(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    choice.as_deref(),
                    leave,
                )?;
                player.json_delta_reply(&pushes, response::rlv2_sacrifice_choice_body)
            });
        UnlockBuff { theme: String, buff: String } =>
            commit_rlv2_progression_request(OP_RLV2_UNLOCK_BUFF, |player, package| {
                let changed = rogue::unlock_buff(&mut player.player, package, &theme, &buff, now)?;
                Ok((changed, player.delta_reply(response::rlv2_unlock_buff_body)))
            });
        RefreshMonthMission { theme: String, index: i64 } =>
            commit_rlv2_progression_request(OP_RLV2_REFRESH_MONTH_MISSION, |staged, package| {
                let changed = rogue::refresh_month_mission(&mut staged.player, package, now, &theme, index)?;
                Ok((changed, staged.delta_reply(response::rlv2_refresh_month_mission_body)))
            });
        ClaimSamples { theme: String, rewards: Vec<String> } =>
            commit_rlv2_progression_request(OP_RLV2_CLAIM_SAMPLES, |player, pkg| {
                let version = player.player.version();
                let items = rogue::claim_samples(&mut player.player, &rogue_context(pkg), now, &theme, &rewards)?;
                let changed = version != player.player.version();
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_claim_samples_body(&to_vec(&items)?, part.as_bytes()))))
            });
        PurchaseLevels { theme: String, reward: String, cost: i64 } =>
            commit_rlv2_progression_request(OP_RLV2_PURCHASE_LEVELS, |player, pkg| {
                let version = player.player.version();
                let items = rogue::purchase_levels(&mut player.player, &rogue_context(pkg), now, &theme, &reward, cost)?;
                let changed = version != player.player.version();
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_purchase_levels_body(&to_vec(&items)?, part.as_bytes()))))
            });
        LeaveSpecialZone => rlv2_leave_special_zone();
        GridZoneMoveTo { route: serde_json::Value } =>
            commit_observed_exploration(OP_RLV2_GRID_ZONE_MOVE_TO, Action::Move, None, |player, package| {
                let pushes = rogue::grid_move_to(&mut player.player, &rogue_context(package), now, &route)?;
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_grid_zone_move_to_body(&to_vec(&pushes)?, part.as_bytes()))))
            });
        GridZoneMoveAndBattleStart {
            route: serde_json::Value,
            stage_id: String,
            squad: serde_json::Value,
        } => rlv2_grid_zone_move_and_battle_start(&route, &stage_id, &squad);
        GridZoneEmptyStep =>
            commit_observed_exploration(OP_RLV2_GRID_ZONE_EMPTY_STEP, Action::Move, None, |player, package| {
                let pushes = rogue::grid_empty_step(&mut player.player, package, now)?;
                let pushes = rlv2_optional_push_bytes(&pushes)?;
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_grid_zone_empty_step_body(part.as_bytes(), pushes.as_deref()))))
            });
        GridZoneReadStepZero =>
            commit_rlv2_progression_request(OP_RLV2_GRID_ZONE_READ_STEP_ZERO, |player, package| {
                let before = player.player.version();
                let pushes = rogue::grid_read_step_zero(&mut player.player, package, now)?;
                let pushes = rlv2_optional_push_bytes(&pushes)?;
                let part = player.take_delta_part();
                Ok((player.player.version() != before, ShardReply::plain(response::rlv2_grid_zone_read_step_zero_body(
                    part.as_bytes(), pushes.as_deref(),
                ))))
            });
    }
}

pub enum Rlv2SarkazCommand {
    LoseFragment {
        fragment_index: String,
    },
    UseInspiration {
        fragment_index: String,
    },
    SetTroopCarry {
        troop_carry: Vec<String>,
    },
    Alchemy {
        leave: bool,
        fragment_index: Vec<String>,
    },
    AlchemyReward {
        index: i64,
    },
    UpgradeNode {
        node_type: String,
    },
}
