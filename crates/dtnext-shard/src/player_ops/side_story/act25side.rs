use dtnext_rules::act25side::{self, Command};

use crate::{response, ShardError};

activity_operation! {
    Act25Side { edition: String, command: Command }
    [OP_ACT25SIDE, "孤星内容包不可用"] |player, package, uid, now| {
        let edition = edition.as_str();
        let encode: fn(act25side::Response, &[u8]) -> Result<Vec<u8>, ShardError> =
            match &command {
                Command::DailyRefresh => |out, delta| {
                    Ok(response::act25side_daily_refresh_body(
                        out.token_delta,
                        out.reach_recv_max,
                        delta,
                    ))
                },
                Command::Harvest => |out, delta| {
                    Ok(response::act25side_harvest_body(
                        &serde_json::to_vec(&out.items)?,
                        &serde_json::to_vec(&out.additional_items)?,
                        delta,
                    ))
                },
                Command::Investigate(_) => {
                    |_, delta| Ok(response::act25side_investigate_body(delta))
                }
                Command::FinishInvestigation(_) => |out, delta| {
                    Ok(response::act25side_finish_investigation_body(
                        &serde_json::to_vec(&out.items)?,
                        delta,
                    ))
                },
            };
        let result = act25side::execute(&mut player.player, package, now, edition, command)?;
        encode(result, player.take_delta_part().as_bytes())
    }
}
