use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act12D6Command, ShardRequest};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let (activity_id, command) = match handler {
        Handler::Act12d6CreateGame => {
            let req = parse!(Act12D6CreateGameRequest);
            (
                Some(req.activity_id),
                Act12D6Command::Create { mode: req.mode },
            )
        }
        Handler::Act12d6GiveUpGame => {
            let req = parse!(Act12D6GiveUpGameRequest);
            (Some(req.activity_id), Act12D6Command::GiveUp)
        }
        Handler::Act12d6FinishGame => {
            let req = parse!(Act12D6FinishGameRequest);
            (Some(req.activity_id), Act12D6Command::Finish)
        }
        Handler::Act12d6UpgradeOutBuff => {
            let req = parse!(Act12D6UpgradeOutBuffRequest);
            (
                Some(req.activity_id),
                Act12D6Command::Upgrade {
                    buff_id: req.buff_id,
                },
            )
        }
        Handler::Act12d6MilestoneReward => {
            let req = parse!(Act12D6MileStoneRewardRequest);
            (
                Some(req.activity_id),
                Act12D6Command::Claim {
                    milestone_id: req.mid,
                },
            )
        }
        Handler::Act12d6MilestoneRewardTryBest => {
            let req = parse!(Act12D6MileStoneRewardTryBestRequest);
            (Some(req.activity_id), Act12D6Command::ClaimAll)
        }
        Handler::Act12d6ChooseInitialRelic => (
            None,
            Act12D6Command::ChooseInitialRelic {
                select: parse!(RoguelikeSelectInitialRelicRequest).select,
            },
        ),
        Handler::Act12d6ChooseInitialScene => (
            None,
            Act12D6Command::ChooseInitialScene {
                choice_id: parse!(RoguelikeSelectInitialChoiceRequest).choice_id,
            },
        ),
        Handler::Act12d6ChooseInitialRecruit => (
            None,
            Act12D6Command::ChooseInitialRecruit {
                select: parse!(RoguelikeSelectInitialRecruitRequest).select,
            },
        ),
        Handler::Act12d6MoveTo => {
            let req = parse!(RoguelikeMoveToRequest);
            let Some((x, y)) = node_position(&req.to) else {
                return Ok(bad_request());
            };
            (None, Act12D6Command::MoveTo { x, y })
        }
        Handler::Act12d6FinishNode => {
            parse!(RoguelikeFinishNodeRequest);
            (None, Act12D6Command::FinishNode)
        }
        Handler::Act12d6BuyGoods => (
            None,
            Act12D6Command::BuyGoods {
                select: parse!(RoguelikeBuyGoodsRequest).select,
            },
        ),
        Handler::Act12d6SelectReward => {
            let req = parse!(RoguelikeSelectRewardRequest);
            if !req.select.is_array() {
                return Ok(bad_request());
            }
            (None, Act12D6Command::SelectReward { select: req.select })
        }
        Handler::Act12d6SelectChoice => (
            None,
            Act12D6Command::SelectChoice {
                choice: parse!(RoguelikeSelectChoiceRequest).choice,
            },
        ),
        Handler::Act12d6ActivateTicket => (
            None,
            Act12D6Command::ActivateTicket {
                ticket_index: parse!(RoguelikeActivateTicketRequest).ticket_index,
            },
        ),
        Handler::Act12d6RecruitChar => {
            let req = parse!(RoguelikeRecruitCharRequest);
            (
                None,
                Act12D6Command::RecruitChar {
                    ticket_index: req.ticket_index,
                    inst_id: req.inst_id,
                },
            )
        }
        Handler::Act12d6UpgradeChar => {
            let req = parse!(RoguelikeUpgradeCharRequest);
            (
                None,
                Act12D6Command::UpgradeChar {
                    ticket_index: req.ticket_index,
                    inst_id: req.inst_id,
                },
            )
        }
        Handler::Act12d6BattleStart => {
            let req = parse!(RoguelikeStartBattleRequest);
            let (Some((x, y)), Some(stage_id)) = (node_position(&req.to), req.stage_id) else {
                return Ok(bad_request());
            };
            if !req.squad.is_null() && !req.squad.is_object() {
                return Ok(bad_request());
            }
            (
                None,
                Act12D6Command::BattleStart {
                    x,
                    y,
                    stage_id,
                    squad: req.squad,
                },
            )
        }
        Handler::Act12d6BattleEnd => {
            let req = parse!(RoguelikeFinishBattleRequest);
            if !req.battle_data.is_object() {
                return Ok(bad_request());
            }
            (
                None,
                Act12D6Command::BattleEnd {
                    data: req.data,
                    battle_data: req.battle_data,
                    battle_log: req.battle_log,
                },
            )
        }
        _ => unreachable!("non-ACT12D6 handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act12D6 {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id: activity_id.unwrap_or_else(|| "act12d6".to_owned()),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}

fn node_position(to: &Value) -> Option<(i64, i64)> {
    let x = to.get("x")?.as_i64()?;
    let y = to.get("y")?.as_i64()?;
    Some((x, y))
}
