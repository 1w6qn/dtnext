use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    profile => request;
    [player_ops::building] { use_item, }
    [player_ops::profile] {
        use_rename_card, change_secretary, set_friend_private, npc_audio_change_lan,
        char_rotation_set_current, char_rotation_set_preset_random,
        char_rotation_delete_preset, char_rotation_update_preset,
    }
    [player_ops::inventory] { buy_ap, exchange_diamond_shard, use_items, }
}
