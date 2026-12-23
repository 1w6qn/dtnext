use dtnext_contract::request;
use dtnext_rules::rlv2::CopperCommand;
use dtnext_shard::player_ops::rlv2::{NodeMissionAction, Rlv2Command, Rlv2Rogue4Command};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, assist, bad_request};

crate::bindings::forward_commands! {
    rlv2;
    [Rlv2Command] {
        create_game, choose_initial_relic, choose_initial_explore_tool,
        choose_initial_recruit_set, set_pinned, set_seed, move_and_battle_start, move_to, select_choice,
        active_recruit_ticket, recruit_char, close_recruit_ticket, recruit_assist_char,
        stash_recruit_ticket, use_stashed_ticket, dice_choice, unlock_buff,
        refresh_month_mission, claim_samples, purchase_levels, bank_withdraw,
        confirm_zone_reward, reroll_node, scrap_lose_scrap as ScrapDiscard, scrap_identify,
        choose_battle_reward, give_up_game, finish_event, confirm_predict, read_ending_change,
        confirm_expedition_return, game_settle, shop_battle_start,
        special_zone_leave as LeaveSpecialZone, grid_zone_empty_step, grid_zone_read_step_zero,
        finish_battle_reward,
    }
}

crate::bindings::player_commands! {
    use_totem(req: request::RL03UseTotemRequest) => Rlv2Command::UseTotem {
        totem_index: req.totem_index,
        node_index: req.node_index.unwrap_or_default(),
    };
    copper_redraw(req: request::RoguelikeRedrawCopperRequest) => Rlv2Command::Copper(CopperCommand::Redraw {
        freeze_indexes: req.freeze_indexes.unwrap_or_default(),
    });
    copper_confirm_draw(_: request::RoguelikeConfirmDrawCopperRequest) =>
        Rlv2Command::Copper(CopperCommand::ConfirmDraw);
    copper_change(req: request::RoguelikeChangeCopperRequest) => Rlv2Command::Copper(CopperCommand::Change {
        index: req.index.unwrap_or_default(),
    });
    copper_gild(req: request::RoguelikeGildRequest) => Rlv2Command::Copper(CopperCommand::Gild {
        choice: req.choice,
        leave: req.leave.unwrap_or(false),
    });
    node_mission_confirm(_: request::RoguelikeConfirmNodeMissionRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::Confirm);
    node_mission_give_up(_: request::RoguelikeGiveUpNodeMissionRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::GiveUp);
    node_mission_close_tip(_: request::RoguelikeReadMissionTipRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::CloseTip);
    lose_fragment(req: request::RL04LoseFragmentRequest) => Rlv2Command::Rogue4(Rlv2Rogue4Command::LoseFragment {
        fragment_index: req.fragment_index,
    });
    use_inspiration(req: request::RL04UseInspirationRequest) => Rlv2Command::Rogue4(Rlv2Rogue4Command::UseInspiration {
        fragment_index: req.fragment_index,
    });
    set_troop_carry(req: request::RL04SetFragmentCharRequest) => Rlv2Command::Rogue4(Rlv2Rogue4Command::SetTroopCarry {
        troop_carry: req.troop_carry,
    });
    alchemy(req: request::RL04StartAlchemyRequest) => Rlv2Command::Rogue4(Rlv2Rogue4Command::Alchemy {
        leave: req.leave,
        fragment_index: req.fragment_index.unwrap_or_default(),
    });
    alchemy_reward(req: request::RL04ClaimAlchemyRewardRequest) =>
        Rlv2Command::Rogue4(Rlv2Rogue4Command::AlchemyReward { index: req.index });
    upgrade_node(req: request::RoguelikeUpgradeNodeRequest) => Rlv2Command::Rogue4(Rlv2Rogue4Command::UpgradeNode {
        node_type: req.node_type,
    });
    expedition_choice(req: request::RoguelikeExpeditionRequest) => Rlv2Command::ExpeditionChoice {
        choice: req.choice,
        leave: req.leave.unwrap_or(false),
    };
    sacrifice_choice(req: request::RoguelikeSacrificeRequest) => Rlv2Command::ScrapSacrificeChoice {
        choice: req.choice,
        leave: req.leave.unwrap_or(false),
    };
    shop_action(req: request::RoguelikeShopActionRequest) => Rlv2Command::ShopAction {
        buy: req.buy.unwrap_or_default(),
        recycle: req.recycle.unwrap_or_default(),
        leave: req.leave.unwrap_or(0) != 0,
    };
    buy_goods(req: request::RoguelikeShopBuyGoodsRequest) => Rlv2Command::ShopAction {
        buy: req.select,
        recycle: Vec::new(),
        leave: req.leave.unwrap_or(0) != 0,
    };
    leave_shop(_: ()) => Rlv2Command::ShopAction {
        buy: Vec::new(),
        recycle: Vec::new(),
        leave: true,
    };
    refresh_shop(_: ()) => Rlv2Command::RefreshShop;
    bank_put(_: ()) => Rlv2Command::BankPut;
    confirm_trader_return(_: ()) => Rlv2Command::ConfirmTraderReturn;
    grid_zone_move_to(req: request::RoguelikeStepMoveToRequest) =>
        Rlv2Command::GridZoneMoveTo { route: serde_json::json!(req.route) };
    grid_zone_move_and_battle_start(req: request::RoguelikeStepMoveToAndStartBattleRequest) => Rlv2Command::GridZoneMoveAndBattleStart {
        route: serde_json::json!(req.route),
        stage_id: req.stage_id,
        squad: req.squad,
    };
    battle_finish(req: request::Rlv2FinishBattleRequest) => Rlv2Command::BattleFinish {
        data: req.data,
        sky_snapshot: req.rlv2_data["battleSnapshot"].as_str().map(str::to_owned),
    };
}

pub(crate) async fn get_ticket_assist_list(
    ctx: PostContext<'_>,
    req: request::RoguelikeGetTicketAssistListRequest,
) -> PlayerResponse {
    assist::ticket_list(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        ctx.clock.server_time_seconds(),
        ctx.endpoint.status,
        req.ticket_index,
        req.profession,
    )
    .await
}

crate::bindings::player_commands! {
    scrap_change_vehicle(req: request::RoguelikeChangeVehicleRequest) prepare {
        let inst_id = if req.to_walk {
            None
        } else {
            let Some(inst_id) = req.scrap_inst_id else {
                return bad_request();
            };
            Some(inst_id)
        };
    } => Rlv2Command::ScrapChangeVehicle { inst_id };
}
