use crate::*;
use dtnext_rules::rhodes_channel::{self as rules, Change, ChannelProgress};

player_operation! {
    ChannelState { change: Option<Change> } [Skip -> ChannelProgress] |worker, uid, now| {
        worker.require_local_save(uid)?;
        if let Some(change) = change {
            worker.request(uid, now, persist::OP_RHODES_CHANNEL)
                .require_store("动态频道需要存档日志")
                .commit_action(|staged, _| Ok(rules::apply(&mut staged.player, change)?))
        } else {
            let staged = worker.player_mut(uid).map_err(anyhow_to_shard)?;
            Ok(rules::read(&mut staged.player)?)
        }
    }
}
