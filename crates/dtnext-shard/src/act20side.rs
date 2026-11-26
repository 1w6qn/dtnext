use dtnext_rules::act20side;
use serde_json::Value;

use super::{
    persist, response, Act20SideCommand, Act20SideScope, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_act20side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT20SIDE, |player, package| {
            if let Some(package) = package {
                act20side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act20side_command(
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
        self.commit_user_request_checked(uid, now, persist::OP_ACT20SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("理想城内容包不可用"))?;
            let encode: fn(&Value, &[u8]) -> Result<Vec<u8>, ShardError> = match &command {
                Act20SideCommand::BattleCar { .. } => {
                    |_, delta| Ok(response::act20side_battle_car_body(delta))
                }
                Act20SideCommand::ExhibitionCar { .. } => {
                    |_, delta| Ok(response::act20side_exhibition_car_body(delta))
                }
                Act20SideCommand::Judge { .. } => |out, delta| {
                    Ok(response::act20side_judge_body(
                        &encode_json(&out["versus"])?,
                        delta,
                    ))
                },
                Act20SideCommand::Pick { .. } => |out, delta| {
                    Ok(response::act20side_pick_body(
                        &encode_json(&out["items"])?,
                        delta,
                    ))
                },
                Act20SideCommand::ClaimPacks { .. } => |out, delta| {
                    Ok(response::act20side_claim_packs_body(
                        &encode_json(&out["items"])?,
                        delta,
                    ))
                },
                Act20SideCommand::Recycle { .. } => |out, delta| {
                    Ok(response::act20side_recycle_body(
                        &encode_json(&out["items"])?,
                        delta,
                    ))
                },
                Act20SideCommand::CompetitionStart { scope, .. } => match scope {
                    Act20SideScope::Activity(_) => |out, delta| {
                        start_body(out, delta, response::act20side_competition_start_body)
                    },
                    Act20SideScope::Retro(_) => |out, delta| {
                        start_body(out, delta, response::act20side_retro_competition_start_body)
                    },
                },
                Act20SideCommand::CompetitionFinish { scope, .. } => match scope {
                    Act20SideScope::Activity(_) => |out, delta| {
                        finish_body(out, delta, response::act20side_competition_finish_body)
                    },
                    Act20SideScope::Retro(_) => |out, delta| {
                        finish_body(
                            out,
                            delta,
                            response::act20side_retro_competition_finish_body,
                        )
                    },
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
            Self::tower_bytes(encode(&out, delta.as_bytes())?)
        })
    }
}

fn encode_json(value: &Value) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}

fn start_body(
    out: &Value,
    delta: &[u8],
    encode: fn(i64, &[u8], i64, bool, bool, bool, &[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, ShardError> {
    Ok(encode(
        0,
        &encode_json(&out["battleId"])?,
        0,
        false,
        false,
        false,
        delta,
    ))
}

type FinishEncoder = fn(
    i64,
    i64,
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    &[u8],
    bool,
    Option<&[u8]>,
    i64,
    i64,
    i64,
    i64,
    &[u8],
    bool,
    &[u8],
) -> Vec<u8>;

fn finish_body(out: &Value, delta: &[u8], encode: FinishEncoder) -> Result<Vec<u8>, ShardError> {
    let score = |key| out[key].as_i64().unwrap_or_default();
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
        score("performance"),
        score("expression"),
        score("operation"),
        score("total"),
        &encode_json(&out["level"])?,
        out["isNew"].as_bool() == Some(true),
        delta,
    ))
}
