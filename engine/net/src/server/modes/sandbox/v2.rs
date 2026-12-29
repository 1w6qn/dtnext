use dtnext_rules::sandbox_v2::Action;
use dtnext_shard::player_ops::sandbox::SandboxV2;

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::json_commands! {
    sandbox_v2 => operation SandboxV2(Action);
}
