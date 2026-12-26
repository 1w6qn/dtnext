use dtnext_contract::request;
use dtnext_rules::rlv2::CopperCommand;
use dtnext_shard::player_ops::rlv2::{NodeMissionAction, Rlv2Command, Rlv2Rogue4Command};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, assist, bad_request};

crate::bindings::forward_commands! {
    rlv2 => [Rlv2Command] {
        use_totem(req) => Rlv2Command::UseTotem {
            totem_index: req.totem_index,
            node_index: req.node_index.unwrap_or_default(),
        };
        copper_redraw(req) => Rlv2Command::Copper(CopperCommand::Redraw {
            freeze_indexes: req.freeze_indexes.unwrap_or_default(),
        });
        copper_confirm_draw(_) =>
            Rlv2Command::Copper(CopperCommand::ConfirmDraw);
        copper_change(req) => Rlv2Command::Copper(CopperCommand::Change {
            index: req.index.unwrap_or_default(),
        });
        copper_gild(req) => Rlv2Command::Copper(CopperCommand::Gild {
            choice: req.choice,
            leave: req.leave.unwrap_or(false),
        });
        node_mission_confirm(_) =>
            Rlv2Command::NodeMission(NodeMissionAction::Confirm);
        node_mission_give_up(_) =>
            Rlv2Command::NodeMission(NodeMissionAction::GiveUp);
        node_mission_close_tip(_) =>
            Rlv2Command::NodeMission(NodeMissionAction::CloseTip);
        lose_fragment(req) => Rlv2Command::Rogue4(Rlv2Rogue4Command::LoseFragment {
            fragment_index: req.fragment_index,
        });
        use_inspiration(req) => Rlv2Command::Rogue4(Rlv2Rogue4Command::UseInspiration {
            fragment_index: req.fragment_index,
        });
        set_troop_carry(req) => Rlv2Command::Rogue4(Rlv2Rogue4Command::SetTroopCarry {
            troop_carry: req.troop_carry,
        });
        alchemy(req) => Rlv2Command::Rogue4(Rlv2Rogue4Command::Alchemy {
            leave: req.leave,
            fragment_index: req.fragment_index.unwrap_or_default(),
        });
        alchemy_reward(req) =>
            Rlv2Command::Rogue4(Rlv2Rogue4Command::AlchemyReward { index: req.index });
        upgrade_node(req) => Rlv2Command::Rogue4(Rlv2Rogue4Command::UpgradeNode {
            node_type: req.node_type,
        });
        expedition_choice(req) => Rlv2Command::ExpeditionChoice {
            choice: req.choice,
            leave: req.leave.unwrap_or(false),
        };
        sacrifice_choice(req) => Rlv2Command::ScrapSacrificeChoice {
            choice: req.choice,
            leave: req.leave.unwrap_or(false),
        };
        shop_action(req) => Rlv2Command::ShopAction {
            buy: req.buy.unwrap_or_default(),
            recycle: req.recycle.unwrap_or_default(),
            leave: req.leave.unwrap_or(0) != 0,
        };
        buy_goods(req) => Rlv2Command::ShopAction {
            buy: req.select,
            recycle: Vec::new(),
            leave: req.leave.unwrap_or(0) != 0,
        };
        leave_shop(_) => Rlv2Command::ShopAction {
            buy: Vec::new(),
            recycle: Vec::new(),
            leave: true,
        };
        grid_zone_move_to(req) =>
            Rlv2Command::GridZoneMoveTo { route: serde_json::json!(req.route) };
        grid_zone_move_and_battle_start(req) => Rlv2Command::GridZoneMoveAndBattleStart {
            route: serde_json::json!(req.route),
            stage_id: req.stage_id,
            squad: req.squad,
        };
        battle_finish(req) => Rlv2Command::BattleFinish {
            data: req.data,
            sky_snapshot: req.rlv2_data["battleSnapshot"].as_str().map(str::to_owned),
        };
        scrap_change_vehicle(req) prepare {
            let inst_id = if req.to_walk {
                None
            } else {
                let Some(inst_id) = req.scrap_inst_id else {
                    return bad_request();
                };
                Some(inst_id)
            };
        } => Rlv2Command::ScrapChangeVehicle { inst_id };
    };
    manual { get_ticket_assist_list, }
    [Rlv2Command] {
        scrap_lose_scrap as ScrapDiscard,
        special_zone_leave as LeaveSpecialZone,
    }
}

pub(crate) async fn get_ticket_assist_list(
    ctx: PostContext<'_>,
    req: request::RoguelikeGetTicketAssistListRequest,
) -> PlayerResponse {
    assist::ticket_list(
        ctx.state,
        ctx.uid.as_str(),
        ctx.now,
        ctx.endpoint.status,
        req.ticket_index,
        req.profession,
    )
    .await
}
