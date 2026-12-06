use crate::{ControlError, ControlReply, ControlResult, PlayerState, ShardWorker};
use serde_json::json;

const REPLAYS: &[&str] = &[dtnext_state::EXT_PARTITION, "battle", "replays"];
const LEGACY: &[&str] = &["dungeon", "battleReplays"];
const MAX_REPLAY_BYTES: usize = 8 * 1024 * 1024;

fn valid_stage(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
}

fn flagged(player: &mut PlayerState, stage: &str) -> bool {
    player.get_i64(&["dungeon", "stages", stage, "hasBattleReplay"]) == Some(1)
}

pub(super) fn replay_index(player: &mut PlayerState) -> ControlResult {
    let mut stages = std::collections::BTreeSet::new();
    for path in [REPLAYS, LEGACY] {
        for id in player.object_keys(path).unwrap_or_default() {
            if valid_stage(&id) && flagged(player, &id) {
                stages.insert(id);
            }
        }
    }
    // Limit index allocation independently of separately bounded per-replay downloads.
    let rows = stages
        .into_iter()
        .map(|stage| json!({ "stageId": stage }))
        .collect::<Vec<_>>();
    let data =
        serde_json::to_vec(&rows).map_err(|_| ControlError::new("cannot encode replay index"))?;
    if data.len() > 256 * 1024 {
        return Err(ControlError::new("replay index too large"));
    }
    Ok(ControlReply::Partition(Some(data)))
}

impl ShardWorker {
    pub(super) fn control_read_replay(&mut self, uid: &str, stage: &str) -> ControlResult {
        crate::validate_control_token(uid, "uid")?;
        if !valid_stage(stage) {
            return Err(ControlError::new("invalid replay stage"));
        }
        if !self
            .known_player(uid)
            .map_err(|_| ControlError::new("could not load replay player"))?
        {
            return Ok(ControlReply::Replay(None));
        }
        let player = &mut self
            .player_mut(uid)
            .map_err(|_| ControlError::new("could not load replay player"))?
            .player;
        if !flagged(player, stage) {
            return Ok(ControlReply::Replay(None));
        }
        for path in [REPLAYS, LEGACY] {
            let full_path = path
                .iter()
                .copied()
                .chain(std::iter::once(stage))
                .collect::<Vec<_>>();
            if let Some(replay) = player.get_str(&full_path).filter(|s| !s.trim().is_empty()) {
                if replay.len() > MAX_REPLAY_BYTES {
                    return Err(ControlError::new("saved replay too large"));
                }
                return Ok(ControlReply::Replay(Some(replay)));
            }
        }
        Ok(ControlReply::Replay(None))
    }
}
