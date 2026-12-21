mod social;

use crate::activities::response_field;
use crate::player_ops::side_story::{Act20SideCommand, Act20SideScope};
use crate::reply::required_i64;
use crate::{ShardError, ShardResult, ShardWorker, persist, response};
use dtnext_rules::act20side;
use serde_json::Value;

enum Reply {
    Delta(fn(&[u8]) -> Vec<u8>),
    Field(&'static str, fn(&[u8], &[u8]) -> Vec<u8>),
    Start { retro: bool },
    Finish { retro: bool },
}

impl ShardWorker {
    pub(crate) fn refresh_act20side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT20SIDE, act20side::refresh)
    }

    pub(crate) fn act20side_command(
        &mut self,
        uid: &str,
        now: i64,
        mut command: Act20SideCommand,
    ) -> ShardResult {
        if self.store.is_none() {
            if let Act20SideCommand::Judge { candidates, .. } = &mut command {
                candidates.clear();
            }
        }
        self.commit_package_request(uid, now, persist::OP_ACT20SIDE, "理想城内容包不可用", |player, package| {
            let reply = match &command {
                Act20SideCommand::BattleCar { .. } => Reply::Delta(response::act20side_battle_car_body),
                Act20SideCommand::ExhibitionCar { .. } => Reply::Delta(response::act20side_exhibition_car_body),
                Act20SideCommand::Judge { .. } => Reply::Field("versus", response::act20side_judge_body),
                Act20SideCommand::Pick { .. } => Reply::Field("items", response::act20side_pick_body),
                Act20SideCommand::ClaimPacks { .. } => Reply::Field("items", response::act20side_claim_packs_body),
                Act20SideCommand::Recycle { .. } => Reply::Field("items", response::act20side_recycle_body),
                Act20SideCommand::CompetitionStart { scope, .. } => Reply::Start {
                    retro: matches!(scope, Act20SideScope::Retro(_)),
                },
                Act20SideCommand::CompetitionFinish { scope, .. } => Reply::Finish {
                    retro: matches!(scope, Act20SideScope::Retro(_)),
                },
            };
            let out = act20side::execute(
                &mut player.player,
                package,
                now,
                command,
                rand::random(),
                uid,
            )?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            Ok(match reply {
                Reply::Delta(encode) => encode(delta),
                Reply::Field(field, encode) => encode(&response_field(&out, "理想城", field)?, delta),
                Reply::Start { retro } => {
                    let encode = if retro {
                        response::act20side_retro_competition_start_body
                    } else {
                        response::act20side_competition_start_body
                    };
                    let battle_id = response_field(&out, "理想城", "battleId")?;
                    encode(0, &battle_id, 0, false, false, false, delta)
                }
                Reply::Finish { retro } => finish_body(&out, delta, retro)?,
            })
        })
    }
}

fn finish_body(out: &Value, delta: &[u8], retro: bool) -> Result<Vec<u8>, ShardError> {
    let encode = if retro {
        response::act20side_retro_competition_finish_body
    } else {
        response::act20side_competition_finish_body
    };
    let score = |key: &str| required_i64(out, "理想城", key);
    let is_new = out["isNew"].as_bool().ok_or_else(|| ShardError::internal("理想城响应缺少布尔值 isNew"))?;
    Ok(encode(
        0,
        0,
        b"0",
        b"0",
        b"null",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        b"[]",
        false,
        None,
        score("performance")?,
        score("expression")?,
        score("operation")?,
        score("total")?,
        &response_field(out, "理想城", "level")?,
        is_new,
        delta,
    ))
}
