use dtnext_contract::request;
use dtnext_rules::rlv2::CopperCommand;
use dtnext_shard::player_ops::rlv2::{NodeMissionAction, Rlv2Command, Rlv2Rogue4Command};

use crate::server::bindings::PlayerResponse;
use crate::server::{PostContext, assist, bad_request};

crate::server::bindings::forward_commands! {
    rlv2 => [Rlv2Command] {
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
    [Rlv2Command, recycle = Vec::new()] { buy_goods as ShopAction, }
    [Rlv2Command, buy = Vec::new(), recycle = Vec::new(), leave = true] { leave_shop as ShopAction, }
    [Rlv2Command] {
        scrap_lose_scrap as ScrapDiscard,
        special_zone_leave as LeaveSpecialZone,
        sacrifice_choice as ScrapSacrificeChoice,
    }
    [Rlv2Command { Copper(CopperCommand) }] {
        copper_redraw as Redraw, copper_confirm_draw as ConfirmDraw,
        copper_change as Change, copper_gild as Gild,
    }
    [Rlv2Command { NodeMission(NodeMissionAction) }] {
        node_mission_confirm as Confirm, node_mission_give_up as GiveUp,
        node_mission_close_tip as CloseTip,
    }
    [Rlv2Command { Rogue4(Rlv2Rogue4Command) }] {
        lose_fragment, use_inspiration, set_troop_carry, alchemy, alchemy_reward, upgrade_node,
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
