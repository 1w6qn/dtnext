use dtnext_contract::{request, response};
use dtnext_rules::act25side::{self, Action, Command, Outcome};
use dtnext_shard::player_ops::side_story::ACT25SIDE_UPDATE;
use dtnext_shard::PlayerUpdate;
use serde_json::to_vec;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

const UPDATE: PlayerUpdate<Command, Outcome> =
    PlayerUpdate::new(ACT25SIDE_UPDATE, act25side::execute, encode);

crate::bindings::player_commands! {
    daily_refresh(req: request::Act25sideDailyRefreshRequest) => UPDATE.bind(Command {
        edition: req.act_id,
        action: Action::DailyRefresh,
    });
    harvest(req: request::Act25sideDailyHarvestRequest) => UPDATE.bind(Command {
        edition: req.act_id,
        action: Action::Harvest,
    });
    investigate(req: request::Act25sideResearchRequest) => UPDATE.bind(Command {
        edition: req.act_id,
        action: Action::Investigate(req.area_id),
    });
    finish_investigation(req: request::Act25sideFinishInvestigationRequest) => UPDATE.bind(Command {
        edition: req.act_id,
        action: Action::FinishInvestigation(req.area_id),
    });
}

fn encode(outcome: Outcome, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    Ok(match outcome {
        Outcome::DailyRefresh { token_delta, reach_recv_max } => {
            response::act25side_daily_refresh_body(token_delta, reach_recv_max, delta)
        }
        Outcome::Harvest { items, additional_items } => {
            response::act25side_harvest_body(&to_vec(&items)?, &to_vec(&additional_items)?, delta)
        }
        Outcome::InvestigationStarted => response::act25side_investigate_body(delta),
        Outcome::InvestigationFinished(items) => {
            response::act25side_finish_investigation_body(&to_vec(&items)?, delta)
        }
    })
}
