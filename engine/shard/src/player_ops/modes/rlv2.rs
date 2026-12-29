use crate::persist::*;
use crate::modes::rlv2::{Effects, TransitionReply, require_package, rlv2_optional_push_bytes};
use crate::{PlayerWorker, ShardError, ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_rules::rlv2::{self as rogue, context as rogue_context};
use dtnext_rules::rlv2::inspection::{Action, Observation};
use serde_json::to_vec;

pub use dtnext_rules::rlv2::NodeMissionAction;

fn reply_with_pushes(
    player: &mut PlayerWorker,
    pushes: &[serde_json::Value],
    encode: impl FnOnce(&[u8], Option<&[u8]>) -> Vec<u8>,
) -> ShardResult {
    let pushes = rlv2_optional_push_bytes(pushes)?;
    Ok(player.delta_reply(|delta| encode(delta, pushes.as_deref())))
}

fn recruit_reply(
    player: &mut PlayerWorker,
    outcome: rogue::RecruitOutcome,
    encode: fn(&[u8], &[u8], Option<&[u8]>) -> Vec<u8>,
) -> ShardResult<TransitionReply> {
    let chars = to_vec(&outcome.chars)?;
    let reply = reply_with_pushes(player, &outcome.pushes, |delta, pushes| encode(&chars, delta, pushes))?;
    Ok(TransitionReply(outcome.changed, reply))
}

macro_rules! rogue_action {
    (|$package:tt| $out:tt = $rule:ident($($param:expr),*)
        $(push($pushes:ident))? $(log($($fields:tt)+))?
        => $reply:ident $(($($prefix:expr),+))? $([$json:expr])? $(transition($changed:expr))?
    ) => {
        |player, $package| {
            let $out = rogue::$rule(&mut player.player $(, $param)*)?;
            $(let $pushes = rlv2_optional_push_bytes(&$pushes)?;)?
            $(operation_info!("rlv2", $($fields)+);)?
            let result: crate::ShardResult = player_rules!(@reply player, $reply $(($($prefix),+))? $([$json])?);
            result$(.map(|reply| TransitionReply($changed, reply)))?
        }
    };
}

player_commands! {
    Rlv2Command [Ordinary] |worker, uid, now|
    prepare {
        let package = worker.resources.package.clone();
        let state = &mut worker.player_mut(uid).map_err(crate::anyhow_to_shard)?.player;
        if rogue::preset_expired(state, require_package(package.as_deref())?, now) {
            return worker.request(uid, now, OP_RLV2_GIVE_UP_GAME).commit_rlv2(Effects::PLAIN, |player, pkg| {
                rogue::expire_preset(&mut player.player, pkg, now)?;
                Ok(player.delta_reply(|delta| response::rlv2_finish_event_body(None, delta)))
            });
        }
    }
    {
        Copper(command: dtnext_rules::rlv2::CopperCommand) => rlv2_copper(command);
        NodeMission(action: NodeMissionAction) =>
            request(OP_RLV2_NODE_MISSION).commit_action(|worker, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
                rogue::node_mission(&mut worker.player, package, action)?;
                Ok(worker.delta_reply(response::rlv2_node_mission_confirm_body))
            });
        ExpeditionChoice { choice: Option<String>, leave: bool } =>
            request(OP_RLV2_EXPEDITION_CHOICE).commit_rlv2(Effects::PUSHES, |player, package| {
                let pushes = rogue::expedition_choice(&mut player.player, package, now, choice.as_deref(), leave)?;
                reply_with_pushes(player, &pushes, response::rlv2_expedition_choice_body)
            });
        ConfirmExpeditionReturn =>
            request(OP_RLV2_CONFIRM_EXPEDITION_RETURN).commit_rlv2(Effects::PUSHES, rogue_action! {
                |package| _ = confirm_expedition_return(&rogue_context(package), now)
                => rlv2_confirm_expedition_return_body
            });
        SetSeed { theme: String, activity_id: String, seed: String } =>
            request(OP_RLV2_SET_SEED).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| code = set_seed(package, now, &theme, &activity_id, &seed)
                => rlv2_set_seed_body(code)
            });
        CreateGame {
            theme: String,
            mode: String,
            mode_grade: i64,
            predefined_id: Option<String>,
            activity_id: Option<String>,
        } => rlv2_create_game(&theme, &mode, mode_grade, predefined_id.as_deref(), activity_id.as_deref());
        ChooseInitialRelic { select: String } =>
            request(OP_RLV2_CHOOSE_INITIAL_RELIC).commit_rlv2(Effects::PUSH_ON_CHANGE.observe(Action::Band, None), rogue_action! {
                |package| pushes = choose_initial_relic(&rogue_context(package), now, &select)
                push(pushes)
                => rlv2_choose_initial_relic_body(pushes.as_deref())
            });
        ChooseInitialRecruitSet { select: String } =>
            request(OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET).commit_rlv2(Effects::PLAIN.observe(Action::RecruitSet, Some(&select)), rogue_action! {
                |package| _ = choose_initial_recruit_set(package, now, &select)
                => rlv2_choose_initial_recruit_set_body
            });
        /// 无对局时可以直接放弃。
        GiveUpGame =>
            request(OP_RLV2_GIVE_UP_GAME).commit_rlv2(Effects::PLAIN.observe(Action::Leave, None), rogue_action! {
                |package| _ = give_up_game(package, now)
                => rlv2_give_up_game_body
            });
        FinishEvent =>
            request(OP_RLV2_FINISH_EVENT).commit_rlv2(Effects::PUSH_ON_CHANGE.observe(Action::Event, None), rogue_action! {
                |package| pushes = finish_event(&rogue_context(package), now) push(pushes)
                => rlv2_finish_event_body(pushes.as_deref())
            });
        ConfirmPredict =>
            request(OP_RLV2_CONFIRM_PREDICT).commit_action(rogue_action! {
                |_| _ = confirm_predict()
                log("rlv2 confirmPredict")
                => rlv2_confirm_predict_body
            });
        UseTotem { totem_index: Vec<String>, node_index: Vec<String> } =>
            request(OP_RLV2_USE_TOTEM).commit_action(|player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
                let outcome = rogue::use_totem(
                    &mut player.player, package, now, &totem_index, &node_index,
                )?;
                let pushes = rlv2_optional_push_bytes(&outcome.pushes)?;
                let targets = to_vec(&outcome.targets)?;
                Ok(player.delta_reply(|delta| response::rlv2_use_totem_body(&targets, delta, pushes.as_deref())))
            });
        MoveAndBattleStart {
            to: serde_json::Value,
            stage_id: Option<String>,
            squad: serde_json::Value,
        } => rlv2_move_and_battle_start(&to, stage_id.as_deref(), &squad);
        BattleFinish { data: String, sky_snapshot: Option<String> } =>
            rlv2_battle_finish(&data, sky_snapshot.as_deref());
        ChooseBattleReward { index: i64, sub: i64 } =>
            request(OP_RLV2_CHOOSE_BATTLE_REWARD).commit_rlv2(Effects::PUSHES.observe(Action::Reward, None), rogue_action! {
                |package| (changed, pushes) = choose_battle_reward(&rogue_context(package), now, index, sub)
                log(index, sub, "rlv2 chooseBattleReward")
                => rlv2_choose_battle_reward_body[pushes] transition(changed)
            });
        FinishBattleReward =>
            request(OP_RLV2_FINISH_BATTLE_REWARD).commit_rlv2(Effects::PUSH_ON_CHANGE.observe(Action::Event, None), rogue_action! {
                |package| pushes = finish_battle_reward(&rogue_context(package), now)
                log("rlv2 finishBattleReward")
                => rlv2_finish_battle_reward_body[pushes]
            });
        MoveTo { to: serde_json::Value } =>
            request(OP_RLV2_MOVE_TO).commit_rlv2(Effects::PUSH_ON_CHANGE.observe(Action::Move, None), rogue_action! {
                |package| _ = move_to(&rogue_context(package), now, &to)
                => rlv2_move_to_body
            });
        SelectChoice { choice: String } =>
            request(OP_RLV2_SELECT_CHOICE).commit_rlv2(Effects::PUSH_ON_CHANGE.observe(Action::Branch, Some(&choice)), |player, package| {
                let outcome = rogue::select_choice(&mut player.player, &rogue_context(package), now, &choice)?;
                let items = to_vec(&outcome.items)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_select_choice_body(
                    &to_vec(&outcome.push_messages)?, &items, part.as_bytes(),
                )))
            });
        ActiveRecruitTicket { id: String } =>
            request(OP_RLV2_ACTIVE_RECRUIT_TICKET).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = active_recruit_ticket(package, &id)
                log(id, changed, "rlv2 activeRecruitTicket")
                => rlv2_active_recruit_ticket_body
            });
        RecruitChar { ticket_index: String, option_id: String } =>
            request(OP_RLV2_RECRUIT_CHAR).commit_rlv2(Effects::PUSHES.observe(Action::Recruit, None), |player, package| {
                let outcome = rogue::recruit_char(
                    &mut player.player, &rogue_context(package), now, &ticket_index, &option_id,
                )?;
                operation_info!("rlv2", ticket_index, option_id, changed = outcome.changed, "rlv2 recruitChar");
                recruit_reply(player, outcome, response::rlv2_recruit_char_body)
            });
        CloseRecruitTicket { id: String } =>
            request(OP_RLV2_CLOSE_RECRUIT_TICKET).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = close_recruit_ticket(package, &id)
                log(id, changed, "rlv2 closeRecruitTicket")
                => rlv2_close_recruit_ticket_body
            });
        RecruitAssistChar {
            ticket_index: String,
            profession: String,
            assist_uid: String,
            assist_char_id: String,
        } =>
            request(OP_RLV2_RECRUIT_ASSIST_CHAR).commit_rlv2(Effects::PUSHES.observe(Action::Assist, None), |player, package| {
                let outcome = rogue::recruit_assist_char(
                    &mut player.player, &rogue_context(package), now, &ticket_index, &profession, &assist_uid, &assist_char_id,
                )?;
                recruit_reply(player, outcome, response::rlv2_recruit_assist_char_body)
            });
        StashRecruitTicket { index: String } =>
            request(OP_RLV2_STASH_RECRUIT_TICKET).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| _ = stash_recruit_ticket(package, &index)
                => rlv2_stash_recruit_ticket_body
            });
        UseStashedTicket { id: String } =>
            request(OP_RLV2_USE_STASHED_TICKET).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| _ = use_stashed_ticket(package, now, &id)
                => rlv2_use_stashed_ticket_body
            });
        DiceChoice { choice: String } =>
            request(OP_RLV2_DICE_CHOICE).commit_rlv2(Effects::PUSHES.observe(Action::Dice, Some(&choice)), rogue_action! {
                |package| pushes = dice_choice(&rogue_context(package), now, &choice) push(pushes)
                log(choice, "rlv2 diceChoice")
                => rlv2_dice_choice_body(pushes.as_deref())
            });
        /// 结算响应需要下发完整的 current 以及 outer 中当前主题的五个分区。
        GameSettle => rlv2_game_settle();
        /// 购买和离店请求共用本操作。
        ShopAction { buy: Vec<String>, recycle: Vec<String>, leave: bool } =>
            request(OP_RLV2_SHOP_ACTION).commit_rlv2(Effects::PUSHES.observe(Action::Shop, None), rogue_action! {
                |package| (changed, pushes) = shop_action_with_pushes(&rogue_context(package), now, &buy, &recycle, leave)
                log(buy = buy.len(), recycle = recycle.len(), leave, changed, "rlv2 shopAction")
                => rlv2_shop_action_body[pushes] transition(changed)
            });
        /// 商店刷新：direct 立即换货；r2 dice 模式先生成 DICE，待 LEAVE 换货。
        RefreshShop =>
            request(OP_RLV2_REFRESH_SHOP).commit_rlv2(Effects::PUSHES, rogue_action! {
                |package| changed = refresh_shop(package, now)
                => rlv2_refresh_shop_body transition(changed)
            });
        BankPut =>
            request(OP_RLV2_BANK_PUT).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = bank_put(package, now)
                log(changed, "rlv2 bankPut")
                => rlv2_bank_put_body
            });
        /// 旧客户端可带 count，2.7.91 发送空对象。
        BankWithdraw { count: Option<i64> } =>
            request(OP_RLV2_BANK_WITHDRAW).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = bank_withdraw(package, count)
                log(changed, count, "rlv2 bankWithdraw")
                => rlv2_bank_withdraw_body
            });
        ConfirmTraderReturn =>
            request(OP_RLV2_CONFIRM_TRADER_RETURN).commit_rlv2(Effects::PLAIN, rogue_action! {
                |_| changed = confirm_trader_return()
                log(changed, "rlv2 confirmTraderReturn")
                => rlv2_confirm_trader_return_body
            });
        ShopBattleStart =>
            request(OP_RLV2_SHOP_BATTLE_START).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = shop_battle_start(package, now)
                log(changed, "rlv2 shopBattleStart")
                => rlv2_shop_battle_start_body
            });
        ReadEndingChange =>
            request(OP_RLV2_READ_ENDING_CHANGE).commit_action(rogue_action! {
                |_| changed = read_ending_change()
                log(changed, "rlv2 readEndingChange")
                => rlv2_read_ending_change_body
            });
        /// id 为空时取消置顶。
        SetPinned { id: Option<String> } =>
            request(OP_RLV2_SET_PINNED).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = set_pinned(package, id.as_deref())
                log(changed, id = ?id.as_deref(), "rlv2 setPinned")
                => rlv2_set_pinned_body
            });
        ChooseInitialExploreTool { select: String } =>
            request(OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL).commit_action(rogue_action! {
                |_| changed = choose_initial_explore_tool(now, &select)
                log(changed, select, "rlv2 chooseInitialExploreTool")
                => rlv2_choose_initial_explore_tool_body
            });
        /// 即使只消费展示标记，客户端也需要完整的 current.player。
        ConfirmZoneReward { item_type: String } =>
            request(OP_RLV2_CONFIRM_ZONE_REWARD).commit_action(|player, package| {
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
                Ok(ShardReply::plain(response::rlv2_confirm_zone_reward_body(part.as_bytes())))
            });
        RerollNode { node_index: String } =>
            request(OP_RLV2_REROLL_NODE).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| changed = reroll_node(package, now, &node_index)
                log(changed, node_index, "rlv2 rerollNode")
                => rlv2_reroll_node_body
            });
        Rogue4(command: Rlv2Rogue4Command) => rlv2_rogue_4_request(command);
        ScrapChangeVehicle { inst_id: Option<String> } =>
            request(OP_RLV2_SCRAP_CHANGE_VEHICLE).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| pushes = scrap_change_vehicle(package, inst_id.as_deref())
                => rlv2_scrap_change_vehicle_body[pushes]
            });
        ScrapDiscard { inst_id: String } =>
            request(OP_RLV2_SCRAP_DISCARD).commit_rlv2(Effects::PUSHES, rogue_action! {
                |package| pushes = scrap_discard(&rogue_context(package), now, &inst_id)
                => rlv2_scrap_lose_scrap_body[pushes]
            });
        ScrapIdentify { count: i64 } =>
            request(OP_RLV2_SCRAP_IDENTIFY).commit_rlv2(Effects::PLAIN, |player, package| {
                let outcome = rogue::scrap_identify(&mut player.player, package, now, count)?;
                let scrap = to_vec(&outcome.scrap)?;
                let legacy = to_vec(&outcome.legacy)?;
                let pushes = to_vec(&outcome.push_messages)?;
                Ok(player.delta_reply(|delta| response::rlv2_scrap_identify_body(&scrap, &legacy, &pushes, delta)))
            });
        ScrapSacrificeChoice { choice: Option<String>, leave: bool } =>
            request(OP_RLV2_SCRAP_SACRIFICE_CHOICE).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| pushes = scrap_sacrifice_choice(&rogue_context(package), now, choice.as_deref(), leave)
                => rlv2_sacrifice_choice_body[pushes]
            });
        UnlockBuff { theme: String, buff: String } =>
            request(OP_RLV2_UNLOCK_BUFF).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| _ = unlock_buff(package, &theme, &buff, now)
                => rlv2_unlock_buff_body
            });
        RefreshMonthMission { theme: String, index: i64 } =>
            request(OP_RLV2_REFRESH_MONTH_MISSION).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| _ = refresh_month_mission(package, now, &theme, index)
                => rlv2_refresh_month_mission_body
            });
        ClaimSamples { theme: String, rewards: Vec<String> } =>
            request(OP_RLV2_CLAIM_SAMPLES).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| items = claim_samples(&rogue_context(package), now, &theme, &rewards)
                => rlv2_claim_samples_body[items]
            });
        PurchaseLevels { theme: String, reward: String, cost: i64 } =>
            request(OP_RLV2_PURCHASE_LEVELS).commit_rlv2(Effects::PLAIN, rogue_action! {
                |package| items = purchase_levels(&rogue_context(package), now, &theme, &reward, cost)
                => rlv2_purchase_levels_body[items]
            });
        LeaveSpecialZone =>
            request(OP_RLV2_SPECIAL_ZONE_LEAVE).commit_rlv2(Effects::PUSHES, rogue_action! {
                |package| _ = leave_special_zone(&rogue_context(package), now)
                => rlv2_special_zone_leave_body
            });
        GridZoneMoveTo { route: serde_json::Value } =>
            request(OP_RLV2_GRID_ZONE_MOVE_TO).commit_rlv2(Effects::PUSHES.observe(Action::Move, None), rogue_action! {
                |package| pushes = grid_move_to(&rogue_context(package), now, &route)
                => rlv2_grid_zone_move_to_body[pushes]
            });
        GridZoneMoveAndBattleStart {
            route: serde_json::Value,
            stage_id: String,
            squad: serde_json::Value,
        } => rlv2_grid_zone_move_and_battle_start(&route, &stage_id, &squad);
        GridZoneEmptyStep =>
            request(OP_RLV2_GRID_ZONE_EMPTY_STEP).commit_rlv2(Effects::PUSHES.observe(Action::Move, None), |player, package| {
                let pushes = rogue::grid_empty_step(&mut player.player, package, now)?;
                reply_with_pushes(player, &pushes, response::rlv2_grid_zone_empty_step_body)
            });
        GridZoneReadStepZero =>
            request(OP_RLV2_GRID_ZONE_READ_STEP_ZERO).commit_rlv2(Effects::PUSH_ON_CHANGE, |player, package| {
                let pushes = rogue::grid_read_step_zero(&mut player.player, package, now)?;
                reply_with_pushes(player, &pushes, response::rlv2_grid_zone_read_step_zero_body)
            });
    }
}

player_operation! {
    TicketAssistPage { profession: String }
    [Skip -> u64] |worker, uid, _now| {
        let player = worker.player_mut(uid).map_err(crate::anyhow_to_shard)?;
        Ok(dtnext_rules::social::ticket_assist_page(&mut player.player, &profession)?)
    }
}

player_operation! {
    GetTicketAssistList {
        ticket_index: String, profession: String, page: u64, assist_list: Vec<serde_json::Value>,
    }
    [Ordinary -> Option<ShardReply>] |worker, uid, now| {
        worker.request(uid, now, OP_RLV2_GET_TICKET_ASSIST_LIST).commit_action(|player, package| {
            let package = require_package(package)?;
            let accepted = dtnext_rules::social::finish_ticket_assist_page(&mut player.player, &profession, page,
                |state| rogue::get_ticket_assist_list(state, package, &ticket_index, &profession, &assist_list))?;
            if !accepted { return Ok(None); }
            Ok(Some(player.delta_reply(response::rlv2_get_ticket_assist_list_body)))
        })
    }
}

pub enum Rlv2Rogue4Command {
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
