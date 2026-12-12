use crate::{persist, ShardError, ShardWorker};
use dtnext_ops::building_room::{EditError as Error, EditResult, EditRoom, RoomAction};
use dtnext_rules::{base_inspection, construction};
use serde_json::{json, Value};

fn stamp(slot: Option<&Value>) -> (i64, i64, &str) {
    slot.map_or((-1, 0, "NONE"), |slot| (
        slot["state"].as_i64().unwrap_or(-1),
        slot["level"].as_i64().unwrap_or(0),
        slot["roomId"].as_str().unwrap_or("NONE"),
    ))
}

impl ShardWorker {
    pub(crate) fn control_edit_building_room(&mut self, uid: &str, now: i64, edit: EditRoom) -> EditResult {
        let valid = |id: &str| (1..=64).contains(&id.len()) && id.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        if crate::validate_control_token(uid, "uid").is_err()
            || !valid(&edit.slot) || !valid(&edit.expected_room)
            || !(-1..=2).contains(&edit.expected_state) || !(0..=20).contains(&edit.expected_level)
        {
            return Err(Error::Invalid);
        }
        if self.store.is_none() || self.resources.package.is_none() {
            return Err(Error::Unavailable);
        }
        if !self.known_player(uid).map_err(|_| Error::Unavailable)? {
            return Err(Error::Missing);
        }
        let id = edit.slot.as_str();
        let path = ["building", "roomSlots", id];
        let player = &mut self.player_mut(uid).map_err(|_| Error::Unavailable)?.player;
        if !player.contains(&["building"]) {
            return Err(Error::Missing);
        }
        let view = player.get(&path);
        let (state, level, room) = stamp(view.as_ref());
        if (state, level, room) != (edit.expected_state, edit.expected_level, edit.expected_room.as_str()) {
            return Err(Error::Conflict);
        }
        if matches!(&edit.action, RoomAction::Downgrade) {
            let staff = view.as_ref().and_then(|v| v["charInstIds"].as_array())
                .into_iter().flatten().filter(|id| id.as_i64().is_some_and(|n| n > 0)).count() as i64;
            let capacity = self.resources.package.as_ref().and_then(|package|
                dtnext_rules::room::room_capacity(package, room, level - 1)).unwrap_or(0);
            if staff > capacity {
                return Err(Error::Rejected);
            }
        }
        let result = match &edit.action {
            RoomAction::Clean if state == -1 => self.clean_room_slot(uid, now, id).map(drop),
            RoomAction::Build { room } if state == 0 && valid(room) && room != "NONE" =>
                self.build_room(uid, now, id, room).map(drop),
            RoomAction::Upgrade if state == 2 && level > 0 =>
                self.upgrade_room(uid, now, id, level + 1).map(drop),
            RoomAction::Finish if state == 1 && level > 0 =>
                self.complete_upgrade_room(uid, now, id, level).map(drop),
            RoomAction::Downgrade if state == 2 && level > 1 =>
                self.degrade_room(uid, now, id, Some(level)).map(drop),
            RoomAction::Demolish if state == 2 && level == 1 && base_inspection::REMOVABLE.contains(&room) =>
                self.commit_user_request_checked(uid, now, persist::OP_OPERATOR_DEMOLISH_ROOM, |staged, package| {
                    construction::apply_timed_change(
                        &mut staged.player, package, now,
                        |player| construction::demolish_empty_room(player, package, id),
                        |applied| *applied,
                    ).map_err(ShardError::from)?;
                    Ok(())
                }),
            _ => return Err(Error::Invalid),
        };
        match result {
            Ok(_) => {},
            Err(err) if err.status < 500 => return Err(Error::Rejected),
            Err(_) => return Err(Error::Unavailable),
        }
        let player = &mut self.player_mut(uid).map_err(|_| Error::Unavailable)?.player;
        let updated = player.get(&path);
        if stamp(updated.as_ref()) == (state, level, room) {
            return Err(Error::Rejected);
        }
        let (state, level, room) = stamp(updated.as_ref());
        tracing::info!(uid, slot=id, state, level, room, "local operator base room edited");
        Ok(json!({"id":id, "state":state, "level":level, "roomId":room}))
    }
}
