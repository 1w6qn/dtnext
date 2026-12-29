use super::*;

impl Lobby {
    pub fn queue(
        &mut self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        mut choices: Vec<(String, i32)>,
    ) -> Value {
        choices.sort_unstable();
        choices.dedup();
        if activity != ID {
            return json!({"result":1});
        }
        if let Some(room) = self.rooms.values().find(|room| room.contains(uid)) {
            return json!({"result":i32::from(!room.matched)});
        }
        if self.rooms.len() >= MAX_ROOMS {
            return json!({"result":2});
        }
        let now = Instant::now();
        if let Some((other, common)) = self.find_opponent(uid, &choices, now) {
            let (stage, pos) = *common.choose(&mut OsRng).expect("compatible match");
            let opponent = self
                .queue
                .remove(&other)
                .expect("matched queue entry exists");
            self.queue.remove(uid);
            let id = self.room_id();
            let mut room = Room::new(
                id.clone(),
                &other,
                opponent.address,
                stage.clone(),
                3 - *pos,
                opponent.profile,
                false,
                true,
            );
            room.add(uid, profile);
            self.rooms.insert(id, room);
        } else {
            if self.queue.len() >= MAX_ROOMS && !self.queue.contains_key(uid) {
                self.expire_queue();
                if self.queue.len() >= MAX_ROOMS {
                    return json!({"result":2});
                }
            }
            self.queue.insert(
                uid.to_owned(),
                Queued {
                    profile,
                    address,
                    choices,
                    expires: now + MATCH_WAIT,
                },
            );
        }
        json!({"result":0})
    }

    fn find_opponent<'a>(
        &self,
        uid: &str,
        choices: &'a [(String, i32)],
        now: Instant,
    ) -> Option<(String, Vec<&'a (String, i32)>)> {
        self.queue
            .iter()
            .filter(|(other, entry)| other.as_str() != uid && now < entry.expires)
            .filter_map(|(other, entry)| {
                let common: Vec<_> = choices
                    .iter()
                    .filter(|(stage, pos)| {
                        entry.choices.iter().any(|(their_stage, their_pos)| {
                            their_stage == stage && their_pos != pos
                        })
                    })
                    .collect();
                (!common.is_empty()).then_some((entry.expires, other, common))
            })
            .min_by_key(|(expires, _, _)| *expires)
            .map(|(_, other, common)| (other.clone(), common))
    }

    pub fn expire_queue(&mut self) {
        let now = Instant::now();
        self.queue.retain(|_, entry| now < entry.expires);
    }
}
