use dtnext_contract::request;
use dtnext_rules::act46side::{Mining, MoveTo};

pub(crate) fn move_to(req: request::MonopolyMoveRequest) -> Option<MoveTo> {
    Some(MoveTo { activity_id: req.activity_id, index: req.index.try_into().ok()? })
}

pub(crate) fn mining(req: request::MonopolyMiningRequest) -> Option<Mining> {
    Some(Mining { activity_id: req.activity_id, index: req.index.try_into().ok()? })
}
