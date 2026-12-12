use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act12D6, Act12D6Command};
use serde_json::Value;

crate::bindings::player_commands! {
    create_game(req: request::Act12D6CreateGameRequest) => Act12D6 {
        activity_id: req.activity_id,
        command: Act12D6Command::Create { mode: req.mode },
    };
    give_up_game(req: request::Act12D6GiveUpGameRequest) =>
        Act12D6 { activity_id: req.activity_id, command: Act12D6Command::GiveUp };
    finish_game(req: request::Act12D6FinishGameRequest) =>
        Act12D6 { activity_id: req.activity_id, command: Act12D6Command::Finish };
    upgrade_out_buff(req: request::Act12D6UpgradeOutBuffRequest) => Act12D6 {
        activity_id: req.activity_id,
        command: Act12D6Command::Upgrade { buff_id: req.buff_id },
    };
    milestone_reward(req: request::Act12D6MileStoneRewardRequest) => Act12D6 {
        activity_id: req.activity_id,
        command: Act12D6Command::Claim { milestone_id: req.mid },
    };
    milestone_reward_try_best(req: request::Act12D6MileStoneRewardTryBestRequest) =>
        Act12D6 { activity_id: req.activity_id, command: Act12D6Command::ClaimAll };
    choose_initial_relic(req: request::RoguelikeSelectInitialRelicRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::ChooseInitialRelic { select: req.select },
    };
    choose_initial_scene(req: request::RoguelikeSelectInitialChoiceRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::ChooseInitialScene { choice_id: req.choice_id },
    };
    choose_initial_recruit(req: request::RoguelikeSelectInitialRecruitRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::ChooseInitialRecruit { select: req.select },
    };
}

pub(crate) async fn move_to(
    ctx: PostContext<'_>,
    req: request::RoguelikeMoveToRequest,
) -> PlayerResponse {
    let Some((x, y)) = node_position(&req.to) else {
        return bad_request();
    };
    ctx.player()
        .execute(Act12D6 { activity_id: "act12d6".to_owned(), command: Act12D6Command::MoveTo { x, y } })
        .await
}

crate::bindings::player_commands! {
    finish_node(_: request::RoguelikeFinishNodeRequest) =>
        Act12D6 { activity_id: "act12d6".to_owned(), command: Act12D6Command::FinishNode };
    buy_goods(req: request::RoguelikeBuyGoodsRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::BuyGoods { select: req.select },
    };
}

pub(crate) async fn select_reward(
    ctx: PostContext<'_>,
    req: request::RoguelikeSelectRewardRequest,
) -> PlayerResponse {
    if !req.select.is_array() {
        return bad_request();
    }
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::SelectReward { select: req.select },
        })
        .await
}

crate::bindings::player_commands! {
    select_choice(req: request::RoguelikeSelectChoiceRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::SelectChoice { choice: req.choice },
    };
    activate_ticket(req: request::RoguelikeActivateTicketRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::ActivateTicket { ticket_index: req.ticket_index },
    };
    recruit_char(req: request::RoguelikeRecruitCharRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::RecruitChar {
            ticket_index: req.ticket_index,
            inst_id: req.inst_id,
        },
    };
    upgrade_char(req: request::RoguelikeUpgradeCharRequest) => Act12D6 {
        activity_id: "act12d6".to_owned(),
        command: Act12D6Command::UpgradeChar {
            ticket_index: req.ticket_index,
            inst_id: req.inst_id,
        },
    };
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::RoguelikeStartBattleRequest,
) -> PlayerResponse {
    let (Some((x, y)), Some(stage_id)) = (node_position(&req.to), req.stage_id) else {
        return bad_request();
    };
    if !req.squad.is_null() && !req.squad.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::BattleStart { x, y, stage_id, squad: req.squad },
        })
        .await
}

pub(crate) async fn battle_end(
    ctx: PostContext<'_>,
    req: request::RoguelikeFinishBattleRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::BattleEnd {
                data: req.data,
                battle_data: req.battle_data,
                battle_log: req.battle_log,
            },
        })
        .await
}

fn node_position(to: &Value) -> Option<(i64, i64)> {
    let x = to.get("x")?.as_i64()?;
    let y = to.get("y")?.as_i64()?;
    Some((x, y))
}
