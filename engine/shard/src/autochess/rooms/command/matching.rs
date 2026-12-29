use super::*;

impl RoomCommand<'_, '_> {
    pub(super) fn start_match(
        self,
        room: Option<Room>,
        catalogues: [Option<&AutoChessData>; 2],
    ) -> Reply {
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
        let option = &args["option"];
        let mode = string(option, "mode");
        let range = option["matchType"]
            .as_i64()
            .filter(|range| (0..=1).contains(range))
            .ok_or_else(|| RuleError::bad_request("无效的卫戍协议匹配选项"))?;
        let existing_match = |room: &Room| -> Result<Value, RuleError> {
            if room.activity() != activity || room.mode() != mode {
                return Ok(json!({"result":1}));
            }
            room.match_result(uid)
        };
        if let Some(room) = room {
            return Ok(Some(existing_match(&room)?));
        }
        let trophy = Room::player_trophy(state, activity);
        let prefix = format!("{MATCH}{activity}:{mode}:");
        let mut after = None;
        let qualifies = |candidate: &Room| candidate.matches(activity, mode, trophy, range, now);
        let generation = journal.room_generation.load(Ordering::Relaxed);
        drop(frames);
        let optimistic = journal.next_matching_room(&prefix, &mut after, &qualifies);
        // A room or membership mutation during the scan invalidates its priority.
        let frames = journal.lock()?;
        let mut next = if generation == journal.room_generation.load(Ordering::Relaxed) {
            optimistic?
        } else {
            if let Some(room) = journal.active(
                uid,
                Some(state),
                catalogues.into_iter().flatten(),
                now,
                business_now,
            )? {
                return Ok(Some(existing_match(&room)?));
            }
            after = None;
            journal.next_matching_room(&prefix, &mut after, &qualifies)?
        };
        while let Some(mut candidate) = next {
            let previous = members(&candidate);
            if candidate.release_stale_lobby(data, business_now) {
                journal.write(&candidate, &previous, now)?;
            } else if candidate.join(
                state,
                package,
                data,
                uid,
                business_now,
                identity(String::new()),
                &args["releaseHint"],
                Some(range),
                now,
            )? == 0
            {
                candidate.set_address(uid, string(args, "serverAddress"))?;
                let result = candidate.match_result(uid)?;
                journal.prepare_room(uid, state, &candidate, &previous, now, frames, held)?;
                return Ok(Some(result));
            }
            next = journal.next_matching_room(&prefix, &mut after, &qualifies)?;
        }
        let args = json!({"activityId":activity, "modeId":mode, "matchOpt":range, "matchFlag":true,
                    "serverAddress":string(args, "serverAddress"),"phaseNow":now,"releaseHint":args["releaseHint"]});
        let room = Room::new(
            state,
            package,
            data,
            uid,
            business_now,
            &args,
            journal.new_room_identity(data.is_legacy())?,
            true,
        )?;
        journal.prepare_room(uid, state, &room, &[], now, frames, held)?;

        Ok(Some(json!({"result":0})))
    }

    pub(super) fn query_match(self, room: Option<Room>) -> Reply {
        let Self {
            uid,
            activity,
            args,
            data,
            package,
            business_now,
            now,
            ..
        } = self;
        let Some(mut room) = room.filter(|room| room.activity() == activity) else {
            return Ok(Some(json!({"result":2, "team":null})));
        };
        let previous = members(&room);
        let before = room.revision();
        // 截止时已经成队的匹配优先，迟到的取消请求仍须拿到队伍票据。
        room.sync(package, data, now, business_now)?;
        let cancelled = args["needLeave"].as_i64() == Some(1) && room.cancel_queue(uid, now)?;
        if !cancelled {
            room.set_address(uid, string(args, "serverAddress"))?;
        }
        if room.revision() != before {
            self.stage(&room, &previous)?;
        }

        let result = if cancelled {
            json!({"result":1, "team":null})
        } else {
            room.match_result(uid)?
        };
        Ok(Some(result))
    }
}
