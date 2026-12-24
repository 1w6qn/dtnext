use crate::*;
use dtnext_rules::rhodes_channel::{self as rules, Change, ChannelProgress};

player_operation! {
    ChannelState { change: Option<Change> } [Skip -> ChannelProgress] |worker, uid, now| {
        if !worker.known_player(uid).map_err(anyhow_to_shard)? {
            return Err(ShardError { status:404, body: bytes::Bytes::from_static(br#"{"code":404,"msg":"Local save not found"}"#) });
        }
        if let Some(change) = change {
            worker.commit_required_request(uid, now, persist::OP_RHODES_CHANNEL, dtnext_store::wal::AppendDurability::Flush,
                "动态频道需要存档日志", |staged, _| Ok(rules::apply(&mut staged.player, change)?))
        } else {
            let staged = worker.player_mut(uid).map_err(anyhow_to_shard)?;
            Ok(rules::read(&mut staged.player)?)
        }
    }
}
