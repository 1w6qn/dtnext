use dtnext_contract::{request, response};
use dtnext_rules::act38side::{self, CompletePuzzle, GetInfo, PlateSlot, PuzzleInfo, UseHint};
use dtnext_rules::GrantedItem;
use dtnext_shard::{PlayerUpdate, UpdatePolicy, OP_ACT38SIDE};
use serde_json::{to_vec, Value};

use super::PlayerResponse;
use crate::server::bad_request;
use crate::server::PostContext;

const FIREWORK_UPDATE: UpdatePolicy =
    UpdatePolicy::ordinary(OP_ACT38SIDE, "烟花筹委会内容包不可用");

crate::bindings::player_commands! {
    get_info(request: request::FireworkPuzzleGetInfoRequest) =>
        PlayerUpdate::new(FIREWORK_UPDATE, act38side::get_info, encode_info).bind(GetInfo { activity_id: request.activity_id });
    complete_puzzle(request: request::FireworkCompletePuzzleRequest) prepare {
        let Ok(solution) = serde_json::from_value(request.solution_list) else {
            return bad_request();
        };
    } => PlayerUpdate::new(FIREWORK_UPDATE, act38side::complete_puzzle, encode_completed).bind(CompletePuzzle {
        activity_id: request.activity_id,
        puzzle_id: request.puzzle_id,
        solution,
    });
    use_hint(request: request::FireworkUseHintRequest) prepare {
        let Ok(solution) = serde_json::from_value(request.solution_list) else {
            return bad_request();
        };
    } => PlayerUpdate::new(FIREWORK_UPDATE, act38side::use_hint, encode_hint).bind(UseHint {
        activity_id: request.activity_id,
        puzzle_id: request.puzzle_id,
        solution,
    });
}

fn encode_info(info: PuzzleInfo, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    Ok(response::act38side_get_info_body(
        &to_vec(&info.puzzle_data)?,
        &to_vec(&info.puzzle_info_map)?,
        delta,
    ))
}

fn encode_completed(items: Vec<GrantedItem>, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    let rewards: Vec<_> = items
        .into_iter()
        .map(|item| {
            let mut reward = item.to_json();
            reward["charGet"] = Value::Null;
            reward
        })
        .collect();
    Ok(response::act38side_complete_puzzle_body(
        &to_vec(&rewards)?,
        delta,
    ))
}

fn encode_hint(slot: PlateSlot, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    Ok(response::act38side_use_hint_body(&to_vec(&slot)?, delta))
}
