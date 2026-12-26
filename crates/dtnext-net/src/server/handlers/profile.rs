use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    profile => request {
        change_secretary(req) =>
            player_ops::profile::ChangeSecretary {
                char_inst_id: req.char_inst_id,
                skin_id: Some(req.skin_id),
            };
        set_friend_private(req) =>
            player_ops::profile::SetFriendPrivate {
                enabled: req.new_value != 0,
            };
        npc_audio_change_lan(req) =>
            player_ops::profile::NpcAudioChangeLan {
                char_id: req.id,
                voice_lan: req.voice_lan,
            };
        char_rotation_set_current(req) =>
            player_ops::profile::CharRotationSetCurrent {
                preset_id: req.inst_id,
            };
        char_rotation_set_preset_random(req) =>
            player_ops::profile::CharRotationSetPresetRandom {
                enabled: req.enabled,
                preset_id: req.inst_id.unwrap_or_default(),
            };
        char_rotation_delete_preset(req) =>
            player_ops::profile::CharRotationDeletePreset {
                preset_id: req.inst_id,
            };
        char_rotation_update_preset(req) => player_ops::profile::CharRotationUpdatePreset {
            preset_id: req.inst_id,
            flag: req.flag,
            data: req.data,
        };
    };
    [player_ops::building] { use_item, }
    [player_ops::profile] { use_rename_card, }
    [player_ops::inventory] { buy_ap, exchange_diamond_shard, use_items, }
}
