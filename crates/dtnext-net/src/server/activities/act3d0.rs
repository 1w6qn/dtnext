use crate::bindings::PlayerResponse;
use crate::server::PostContext;

crate::bindings::forward_commands! {
    act3d0;
    [dtnext_shard::player_ops::activity] { get_gacha_info as Act3D0GachaInfo, }
}
