use dtnext_rules::sandbox_v2::Action;
use dtnext_shard::player_ops::sandbox::SandboxV2 as SandboxCommand;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

crate::bindings::json_commands! {
    sandbox_v2 => operation SandboxCommand(Action);
}
