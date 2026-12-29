use crate::{persist, player_ops::building, ShardWorker};
use dtnext_ops::building_room::{EditError as Error, EditResult, EditRoom, RoomAction};
use dtnext_rules::{base_inspection, construction};
use serde_json::{json, Value};

fn stamp(slot: Option<&Value>) -> (i64, i64, &str) {
    slot.map_or((-1, 0, "NONE"), |slot| {
        (
            slot["state"].as_i64().unwrap_or(-1),
            slot["level"].as_i64().unwrap_or(0),
            slot["roomId"].as_str().unwrap_or("NONE"),
        )
    })
}

impl ShardWorker {
    pub(in crate::control) fn control_edit_building_room(
        &mut self,
        uid: &str,
        now: i64,
        edit: EditRoom,
    ) -> EditResult {
        let valid = |id: &str| {
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        };
        if crate::validate_control_token(uid, "uid").is_err()
            || !valid(&edit.slot)
            || !valid(&edit.expected_room)
            || !(-1..=2).contains(&edit.expected_state)
            || !(0..=20).contains(&edit.expected_level)
        {
            return Err(Error::Invalid);
        }
        let player = self
            .building_for_edit(uid)
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Missing)?;
        let id = edit.slot.as_str();
        let path = ["building", "roomSlots", id];
        let view = player.get(&path);
        let (state, level, room) = stamp(view.as_ref());
        if (state, level, room)
            != (
                edit.expected_state,
                edit.expected_level,
                edit.expected_room.as_str(),
            )
        {
            return Err(Error::Conflict);
        }
        let op = match &edit.action {
            RoomAction::Clean if state == -1 => persist::OP_CLEAR_CONSTRUCTION_SLOT,
            RoomAction::Build { room } if state == 0 && valid(room) && room != "NONE" => {
                persist::OP_BUILD_ROOM
            }
            RoomAction::Upgrade if state == 2 && level > 0 => persist::OP_UPGRADE_ROOM,
            RoomAction::Finish if state == 1 && level > 0 => persist::OP_COMPLETE_UPGRADE_ROOM,
            RoomAction::Downgrade if state == 2 && level > 1 => persist::OP_DEGRADE_ROOM,
            RoomAction::Demolish
                if state == 2 && level == 1 && base_inspection::REMOVABLE.contains(&room) =>
            {
                persist::OP_OPERATOR_DEMOLISH_ROOM
            }
            _ => return Err(Error::Invalid),
        };
        let resources = self.resources.clone();
        // 管理回执只返回房间状态，待发增量由角色自己的游戏请求消费。
        let updated = self
            .request(uid, now, op).commit_action(|staged, package| {
                let applied = match &edit.action {
                    RoomAction::Clean => {
                        construction::clean_room_slot(&mut staged.player, package, now, id)?
                            .is_none()
                    }
                    RoomAction::Build { room } => {
                        building::build_room(staged, package, now, id, room)?.built
                    }
                    RoomAction::Upgrade => {
                        building::upgrade_room(staged, &resources.building, now, id, level + 1)?.upgraded
                    }
                    RoomAction::Finish => {
                        !building::complete_upgrade_room(staged, &resources.building, now, id, level)?
                            .completed
                            .is_empty()
                    }
                    RoomAction::Downgrade => {
                        building::degrade_room(staged, &resources.building, now, id, Some(level))?.0
                    }
                    RoomAction::Demolish => construction::apply_timed_change(
                        &mut staged.player,
                        package,
                        now,
                        |player| construction::demolish_empty_room(player, package, id),
                        |applied| *applied,
                    )?,
                };
                if !applied {
                    return Err(dtnext_rules::RuleError::bad_request("房间状态未变化").into());
                }
                Ok(staged.player.get(&path))
            })
            .map_err(|err| {
                if err.status < 500 {
                    Error::Rejected
                } else {
                    Error::Unavailable
                }
            })?;
        let (state, level, room) = stamp(updated.as_ref());
        tracing::info!(
            uid,
            slot = id,
            state,
            level,
            room,
            "local operator base room edited"
        );
        Ok(json!({"id":id, "state":state, "level":level, "roomId":room}))
    }
}
