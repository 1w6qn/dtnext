use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act12D6, Act12D6Command};
use serde_json::Value;

pub(crate) async fn create_game(
    ctx: PostContext<'_>,
    req: request::Act12D6CreateGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: req.activity_id,
            command: Act12D6Command::Create { mode: req.mode },
        })
        .await
}

pub(crate) async fn give_up_game(
    ctx: PostContext<'_>,
    req: request::Act12D6GiveUpGameRequest,
) -> PlayerResponse {
    ctx.player().execute(Act12D6 { activity_id: req.activity_id, command: Act12D6Command::GiveUp }).await
}

pub(crate) async fn finish_game(
    ctx: PostContext<'_>,
    req: request::Act12D6FinishGameRequest,
) -> PlayerResponse {
    ctx.player().execute(Act12D6 { activity_id: req.activity_id, command: Act12D6Command::Finish }).await
}

pub(crate) async fn upgrade_out_buff(
    ctx: PostContext<'_>,
    req: request::Act12D6UpgradeOutBuffRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: req.activity_id,
            command: Act12D6Command::Upgrade { buff_id: req.buff_id },
        })
        .await
}

pub(crate) async fn milestone_reward(
    ctx: PostContext<'_>,
    req: request::Act12D6MileStoneRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: req.activity_id,
            command: Act12D6Command::Claim { milestone_id: req.mid },
        })
        .await
}

pub(crate) async fn milestone_reward_try_best(
    ctx: PostContext<'_>,
    req: request::Act12D6MileStoneRewardTryBestRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 { activity_id: req.activity_id, command: Act12D6Command::ClaimAll })
        .await
}

pub(crate) async fn choose_initial_relic(
    ctx: PostContext<'_>,
    req: request::RoguelikeSelectInitialRelicRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::ChooseInitialRelic { select: req.select },
        })
        .await
}

pub(crate) async fn choose_initial_scene(
    ctx: PostContext<'_>,
    req: request::RoguelikeSelectInitialChoiceRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::ChooseInitialScene { choice_id: req.choice_id },
        })
        .await
}

pub(crate) async fn choose_initial_recruit(
    ctx: PostContext<'_>,
    req: request::RoguelikeSelectInitialRecruitRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::ChooseInitialRecruit { select: req.select },
        })
        .await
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

pub(crate) async fn finish_node(
    ctx: PostContext<'_>,
    _: request::RoguelikeFinishNodeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 { activity_id: "act12d6".to_owned(), command: Act12D6Command::FinishNode })
        .await
}

pub(crate) async fn buy_goods(
    ctx: PostContext<'_>,
    req: request::RoguelikeBuyGoodsRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::BuyGoods { select: req.select },
        })
        .await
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

pub(crate) async fn select_choice(
    ctx: PostContext<'_>,
    req: request::RoguelikeSelectChoiceRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::SelectChoice { choice: req.choice },
        })
        .await
}

pub(crate) async fn activate_ticket(
    ctx: PostContext<'_>,
    req: request::RoguelikeActivateTicketRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::ActivateTicket { ticket_index: req.ticket_index },
        })
        .await
}

pub(crate) async fn recruit_char(
    ctx: PostContext<'_>,
    req: request::RoguelikeRecruitCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::RecruitChar {
                ticket_index: req.ticket_index,
                inst_id: req.inst_id,
            },
        })
        .await
}

pub(crate) async fn upgrade_char(
    ctx: PostContext<'_>,
    req: request::RoguelikeUpgradeCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::UpgradeChar {
                ticket_index: req.ticket_index,
                inst_id: req.inst_id,
            },
        })
        .await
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
