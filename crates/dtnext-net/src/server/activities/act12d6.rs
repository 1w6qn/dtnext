use dtnext_contract::request;
use dtnext_rules::act12d6::{BattleStart, MoveTo};
use serde_json::Value;

pub(crate) fn move_to(req: request::RoguelikeMoveToRequest) -> Option<MoveTo> {
    let (x, y) = node_position(&req.to)?;
    Some(MoveTo { x, y })
}

pub(crate) fn battle_start(req: request::RoguelikeStartBattleRequest) -> Option<BattleStart> {
    let (x, y) = node_position(&req.to)?;
    Some(BattleStart { x, y, stage_id: req.stage_id?, squad: req.squad })
}

fn node_position(to: &Value) -> Option<(i64, i64)> {
    let x = to.get("x")?.as_i64()?;
    let y = to.get("y")?.as_i64()?;
    Some((x, y))
}
