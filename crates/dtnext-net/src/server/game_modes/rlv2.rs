//! 集成战略的请求绑定与分片命令投递。

use dtnext_contract::request;
use dtnext_rules::rlv2::CopperCommand;
use dtnext_shard::player_ops::rlv2::{NodeMissionAction, Rlv2Command, Rlv2SarkazCommand};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, assist, bad_request};

macro_rules! commands {
    ($($name:ident($arg:tt: $input:ty) => $command:expr;)*) => {
        $(pub(crate) async fn $name(ctx: PostContext<'_>, $arg: $input) -> PlayerResponse {
            ctx.player().execute($command).await
        })*
    };
}

commands! {
    create_game(req: request::RoguelikeTopicCreateGameRequest) => Rlv2Command::CreateGame {
        theme: req.theme,
        mode: req.mode,
        mode_grade: req.mode_grade,
        predefined_id: req.predefined_id,
        activity_id: req.activity_id,
    };
    choose_initial_relic(req: request::RoguelikeSelectInitialRelicRequest) =>
        Rlv2Command::ChooseInitialRelic { select: req.select };
    choose_initial_explore_tool(req: request::RoguelikeSelectInitialExploreToolRequest) =>
        Rlv2Command::ChooseInitialExploreTool { select: req.select };
    choose_initial_recruit_set(req: request::RoguelikeSelectInitialRecruitSetRequest) =>
        Rlv2Command::ChooseInitialRecruitSet { select: req.select };
    give_up_game(_: request::RoguelikeTopicGiveUpGameRequest) => Rlv2Command::GiveUpGame;
    finish_event(_: request::RoguelikeFinishEventRequest) => Rlv2Command::FinishEvent;
    confirm_predict(_: request::RoguelikeConfirmPredictRequest) => Rlv2Command::ConfirmPredict;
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
    read_ending_change(_: request::RoguelikeReadEndingChangeRequest) => Rlv2Command::ReadEndingChange;
    node_mission_confirm(_: request::RoguelikeConfirmNodeMissionRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::Confirm);
    node_mission_give_up(_: request::RoguelikeGiveUpNodeMissionRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::GiveUp);
    node_mission_close_tip(_: request::RoguelikeReadMissionTipRequest) =>
        Rlv2Command::NodeMission(NodeMissionAction::CloseTip);
    set_pinned(req: request::RoguelikePinTopicRequest) => Rlv2Command::SetPinned { id: req.id };
    move_and_battle_start(req: request::RoguelikeStartBattleRequest) => Rlv2Command::MoveAndBattleStart {
        to: req.to,
        stage_id: req.stage_id,
        squad: req.squad,
    };
    move_to(req: request::RoguelikeMoveToRequest) => Rlv2Command::MoveTo { to: req.to };
    select_choice(req: request::RoguelikeSelectChoiceRequest) =>
        Rlv2Command::SelectChoice { choice: req.choice };
    active_recruit_ticket(req: request::Rlv2ActivateTicketRequest) =>
        Rlv2Command::ActiveRecruitTicket { id: req.id };
    recruit_char(req: request::Rlv2RecruitCharRequest) => Rlv2Command::RecruitChar {
        ticket_index: req.ticket_index,
        option_id: req.option_id,
    };
    close_recruit_ticket(req: request::RoguelikeCloseTicketRequest) =>
        Rlv2Command::CloseRecruitTicket { id: req.id };
    recruit_assist_char(req: request::RoguelikeRecruitAssistCharRequest) => Rlv2Command::RecruitAssistChar {
        ticket_index: req.ticket_index,
        profession: req.profession,
        assist_uid: req.assist_uid,
        assist_char_id: req.assist_char_id,
    };
    stash_recruit_ticket(req: request::RoguelikeStashTicketRequest) =>
        Rlv2Command::StashRecruitTicket { index: req.index };
    use_stashed_ticket(req: request::RoguelikeStashedTicketUseRequest) =>
        Rlv2Command::UseStashedTicket { id: req.id };
    dice_choice(req: request::RoguelikeDiceChoiceRequest) => Rlv2Command::DiceChoice { choice: req.choice };
    lose_fragment(req: request::RL04LoseFragmentRequest) => Rlv2Command::Sarkaz(Rlv2SarkazCommand::LoseFragment {
        fragment_index: req.fragment_index,
    });
    use_inspiration(req: request::RL04UseInspirationRequest) => Rlv2Command::Sarkaz(Rlv2SarkazCommand::UseInspiration {
        fragment_index: req.fragment_index,
    });
    set_troop_carry(req: request::RL04SetFragmentCharRequest) => Rlv2Command::Sarkaz(Rlv2SarkazCommand::SetTroopCarry {
        troop_carry: req.troop_carry,
    });
    alchemy(req: request::RL04StartAlchemyRequest) => Rlv2Command::Sarkaz(Rlv2SarkazCommand::Alchemy {
        leave: req.leave,
        fragment_index: req.fragment_index.unwrap_or_default(),
    });
    alchemy_reward(req: request::RL04ClaimAlchemyRewardRequest) =>
        Rlv2Command::Sarkaz(Rlv2SarkazCommand::AlchemyReward { index: req.index });
    upgrade_node(req: request::RoguelikeUpgradeNodeRequest) => Rlv2Command::Sarkaz(Rlv2SarkazCommand::UpgradeNode {
        node_type: req.node_type,
    });
    expedition_choice(req: request::RoguelikeExpeditionRequest) => Rlv2Command::ExpeditionChoice {
        choice: req.choice,
        leave: req.leave.unwrap_or(false),
    };
    confirm_expedition_return(_: request::RoguelikeExpedReturnRequest) =>
        Rlv2Command::ConfirmExpeditionReturn;
    unlock_buff(req: request::RoguelikeTopicUnlockBuffRequest) => Rlv2Command::UnlockBuff {
        theme: req.theme,
        buff: req.buff,
    };
    refresh_month_mission(req: request::RoguelikeTopicRefreshMissionRequest) => Rlv2Command::RefreshMonthMission {
        theme: req.theme,
        index: req.index,
    };
    claim_samples(req: request::RoguelikeTopicBpGetRewardRequest) => Rlv2Command::ClaimSamples {
        theme: req.theme,
        rewards: req.rewards,
    };
    purchase_levels(req: request::RoguelikeTopicBattlePassPurchaseRequest) => Rlv2Command::PurchaseLevels {
        theme: req.theme,
        reward: req.reward,
        cost: req.cost,
    };
    sacrifice_choice(req: request::RoguelikeSacrificeRequest) => Rlv2Command::ScrapSacrificeChoice {
        choice: req.choice,
        leave: req.leave.unwrap_or(false),
    };
    game_settle(_: request::RoguelikeTopicGameSettleRequest) => Rlv2Command::GameSettle;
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
    shop_battle_start(_: request::RoguelikeShopBattleRequest) => Rlv2Command::ShopBattleStart;
    bank_put(_: ()) => Rlv2Command::BankPut;
    bank_withdraw(req: request::RoguelikeBankWithdrawRequest) =>
        Rlv2Command::BankWithdraw { count: req.count };
    confirm_trader_return(_: ()) => Rlv2Command::ConfirmTraderReturn;
    confirm_zone_reward(req: request::RoguelikeZoneRewardRequest) =>
        Rlv2Command::ConfirmZoneReward { item_type: req.item_type };
    reroll_node(req: request::RoguelikeRollNodeRequest) =>
        Rlv2Command::RerollNode { node_index: req.node_index };
    scrap_lose_scrap(req: request::RoguelikeDiscardScrapRequest) =>
        Rlv2Command::ScrapDiscard { inst_id: req.inst_id };
    scrap_identify(req: request::RoguelikeSeedIdentifyRequest) =>
        Rlv2Command::ScrapIdentify { count: req.count };
    special_zone_leave(_: request::RoguelikeSpecialZoneLeaveRequest) => Rlv2Command::LeaveSpecialZone;
    grid_zone_move_to(req: request::RoguelikeStepMoveToRequest) =>
        Rlv2Command::GridZoneMoveTo { route: serde_json::json!(req.route) };
    grid_zone_move_and_battle_start(req: request::RoguelikeStepMoveToAndStartBattleRequest) => Rlv2Command::GridZoneMoveAndBattleStart {
        route: serde_json::json!(req.route),
        stage_id: req.stage_id,
        squad: req.squad,
    };
    grid_zone_empty_step(_: request::RoguelikeEmptyStepRequest) => Rlv2Command::GridZoneEmptyStep;
    grid_zone_read_step_zero(_: request::RoguelikeReadStepZeroRequest) => Rlv2Command::GridZoneReadStepZero;
    battle_finish(req: request::Rlv2FinishBattleRequest) => Rlv2Command::BattleFinish {
        data: req.data,
        sky_snapshot: req.rlv2_data["battleSnapshot"].as_str().map(str::to_owned),
    };
    choose_battle_reward(req: request::Rlv2SelectRewardRequest) => Rlv2Command::ChooseBattleReward {
        index: req.index,
        sub: req.sub,
    };
    finish_battle_reward(_: request::RoguelikeFinishRewardRequest) => Rlv2Command::FinishBattleReward;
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

pub(crate) async fn scrap_change_vehicle(
    ctx: PostContext<'_>,
    req: request::RoguelikeChangeVehicleRequest,
) -> PlayerResponse {
    let inst_id = if req.to_walk {
        None
    } else {
        let Some(inst_id) = req.scrap_inst_id else {
            return bad_request();
        };
        Some(inst_id)
    };
    ctx.player()
        .execute(Rlv2Command::ScrapChangeVehicle { inst_id })
        .await
}
