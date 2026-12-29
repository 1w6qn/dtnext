use crate::server::{PlayerResponse, PostContext};
use dtnext_rules::activity_checkin::CheckinAction;
use dtnext_shard::player_ops::activity::ActivityCheckin;

crate::server::bindings::forward_commands! {
    checkin => [ActivityCheckin { action: CheckinAction }];
    [ActivityCheckin { action: CheckinAction }] {
        float_parade_raffle as FloatParade,
        versus_root_sign as VersusSign,
        bless_change_festival_char as ChangeFestivalChar,
    }
}
