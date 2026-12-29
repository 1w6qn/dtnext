use crate::{ControlError, ControlResult, PlayerState, ShardWorker};
use dtnext_ops::read_timing::Phase;
use dtnext_rules::battle::archive;

pub(super) fn replay_index(
    player: &mut PlayerState,
    uid: &str,
    rules: Option<&mut Phase>,
) -> ControlResult<Vec<u8>> {
    let rows = Phase::observe(rules, || archive::live_index(player, uid));
    let data = serde_json::to_vec(&rows)
        .map_err(|_| ControlError::new("cannot encode replay index"))?;
    if data.len() > 1024 * 1024 {
        return Err(ControlError::new(
            "replay index too large; inspect a stopped snapshot",
        ));
    }
    Ok(data)
}

impl ShardWorker {
    pub(super) fn control_read_replay(
        &mut self,
        uid: &str,
        selector: &str,
    ) -> ControlResult<Option<String>> {
        crate::validate_control_token(uid, "uid")?;
        let (stage, record) = selector
            .split_once('~')
            .map_or((selector, None), |(s, id)| (s, Some(id)));
        if !archive::valid_stage(stage) || record.is_some_and(|id| !archive::valid_hash(id)) {
            return Err(ControlError::new("invalid replay selector"));
        }
        if !self
            .known_player(uid)
            .map_err(|_| ControlError::new("could not load replay player"))?
        {
            return Ok(None);
        }
        let player = &mut self
            .player_mut(uid)
            .map_err(|_| ControlError::new("could not load replay player"))?
            .player;
        archive::live_recording(player, uid, stage, record)
            .map_err(|error| ControlError::new(error.to_string()))
    }
}
