use crate::{ControlError, ControlReply, ControlResult, PlayerState, ShardWorker};
use dtnext_ops::read_timing::Phase;
use dtnext_rules::battle::archive;

pub(super) fn replay_index(player: &mut PlayerState, uid: &str, rules: Option<&mut Phase>) -> ControlResult {
    let dungeon = player.get(&["dungeon"]).unwrap_or_default();
    let battle = player
        .get(&[dtnext_state::EXT_PARTITION, "battle"])
        .unwrap_or_default();
    let rows = Phase::observe(rules, || archive::recordings(&dungeon, &battle, "live", uid, None)
        .into_iter()
        .map(|item| item.row)
        .collect::<Vec<_>>());
    let data =
        serde_json::to_vec(&rows).map_err(|_| ControlError::new("cannot encode replay index"))?;
    if data.len() > 1024 * 1024 {
        return Err(ControlError::new(
            "replay index too large; inspect a stopped snapshot",
        ));
    }
    Ok(ControlReply::Partition(Some(data)))
}

impl ShardWorker {
    pub(super) fn control_read_replay(&mut self, uid: &str, selector: &str) -> ControlResult {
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
            return Ok(ControlReply::Replay(None));
        }
        let player = &mut self
            .player_mut(uid)
            .map_err(|_| ControlError::new("could not load replay player"))?
            .player;
        let dungeon = player.get(&["dungeon"]).unwrap_or_default();
        let battle = player
            .get(&[dtnext_state::EXT_PARTITION, "battle"])
            .unwrap_or_default();
        let records = archive::recordings(&dungeon, &battle, "live", uid, Some(stage));
        if records.is_empty() {
            return Ok(ControlReply::Replay(None));
        }
        let selected =
            archive::select(records, record).map_err(|e| ControlError::new(e.to_string()))?;
        archive::decode(selected.encoded, Some(stage))
            .map_err(|e| ControlError::new(e.to_string()))?;
        Ok(ControlReply::Replay(Some(selected.encoded.to_owned())))
    }
}
