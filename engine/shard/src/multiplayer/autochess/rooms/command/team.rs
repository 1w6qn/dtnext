use super::*;

impl RoomCommand<'_, '_> {
    pub(super) fn create(self, mut room: Option<Room>) -> Reply {
        let Self {
            uid,
            activity,
            args,
            data,
            package,
            business_now,
            ..
        } = self;
        let requested_mode = string(args, "modeId");
        if let Some(old) = room.take_if(|room| {
            room.activity() == activity
                && room.mode() != requested_mode
                && room.can_replace_unmatched_queue(uid)
        }) {
            return self.replace_queue(old, requested_mode);
        }
        if let Some(room) = room {
            let compatible = room.activity() == activity && room.mode() == requested_mode;
            return self.resume(room, compatible);
        }
        if !cooperative::multi_mode(data, package, activity, requested_mode, business_now) {
            return Ok(None);
        }
        let identity = self.journal.new_room_identity(data.is_legacy())?;
        let room = Room::new(
            self.state,
            package,
            data,
            uid,
            business_now,
            args,
            identity,
            false,
        )?;

        self.stage(&room, &[])?;
        Ok(Some(team_result(0, Some(room.team(uid)?))))
    }

    fn replace_queue(self, mut old: Room, requested_mode: &str) -> Reply {
        let Self {
            journal,
            state,
            uid,
            activity,
            args,
            data,
            package,
            business_now,
            now,
            frames,
            held,
        } = self;
        // 先校验新模式，失败时保留旧队列。
        let old_members = members(&old);
        if cooperative::multi_mode(data, package, activity, requested_mode, business_now) {
            let replacement = Room::new(
                state,
                package,
                data,
                uid,
                business_now,
                args,
                journal.new_room_identity(data.is_legacy())?,
                false,
            )?;
            let team = replacement.team(uid)?;
            old.cancel_queue(uid, now)?;
            let mut changes = RoomChanges::default();
            journal.stage_room(&mut changes, &old, &old_members, now)?;
            journal.stage_room(&mut changes, &replacement, &[], now)?;
            journal.prepare(uid, state, changes, frames, held)?;
            return Ok(Some(team_result(0, Some(team))));
        }
        let value = autochess::simulation::create_team(
            state,
            package,
            data,
            uid,
            business_now,
            args,
            crate::multiplayer::autochess::single_identity(),
        )?;
        if value["result"] == 0 {
            old.cancel_queue(uid, now)?;
            journal.prepare_room(uid, state, &old, &old_members, now, frames, held)?;
        }
        Ok(Some(value))
    }

    pub(super) fn join(self, room: Option<Room>) -> Reply {
        let Self {
            journal,
            uid,
            activity,
            args,
            data,
            package,
            business_now,
            now,
            ..
        } = self;
        let team_id = string(args, "teamId");
        if let Some(room) = room {
            let compatible = room.id() == team_id && room.activity() == activity;
            return self.resume(room, compatible);
        }
        let Some(mut room) = journal
            .read(team_id)?
            .filter(|room| room.activity() == activity)
        else {
            return Ok(Some(team_result(4, None)));
        };
        let previous = members(&room);
        if room.release_stale_lobby(data, business_now) {
            journal.write(&room, &previous, now)?;
            return Ok(Some(team_result(4, None)));
        }
        let code = room.join(
            self.state,
            package,
            data,
            uid,
            business_now,
            identity(String::new()),
            &args["releaseHint"],
            None,
            now,
        )?;

        if code != 0 {
            return Ok(Some(team_result(code, None)));
        }
        room.set_address(uid, string(args, "serverAddress"))?;
        self.stage(&room, &previous)?;
        Ok(Some(team_result(0, Some(room.team(uid)?))))
    }

    fn resume(self, mut room: Room, compatible: bool) -> Reply {
        let uid = self.uid;
        if !compatible || room.pending_match(uid)? {
            return Ok(Some(team_result(1, None)));
        }
        let before = room.revision();
        room.set_address(uid, string(self.args, "serverAddress"))?;
        if room.revision() != before {
            self.stage(&room, &members(&room))?;
        }
        Ok(Some(team_result(0, Some(room.team(uid)?))))
    }
}
