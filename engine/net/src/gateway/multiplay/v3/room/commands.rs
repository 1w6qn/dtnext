use super::*;

impl Room {
    pub fn team_message(&mut self, uid: &str, id: u64, msg: Message, now: i64) -> io::Result<()> {
        let member = self.members.get(uid).ok_or_else(wire::invalid)?;
        if !member.seat.as_ref().is_some_and(|seat| seat.id == id) {
            return Err(wire::invalid());
        }
        if self.private_room_expired() {
            self.expire_room();
            return Ok(());
        }
        let is_owner = self.owner == uid;
        match msg {
            Message::Leave => {
                member.send(Frame::empty(604));
                self.remove(uid);
            }
            Message::Kick(target)
                if self.phase == PREPARE && !self.matching && is_owner && target != uid =>
            {
                if let Some(target) = self.members.remove(&target) {
                    target.send(wire::number(618, 1));
                    self.stages.clone_from(&self.owner_stages);
                }
            }
            Message::Chat(theme, emoji)
                if self.phase != SHOW && theme.len() <= 128 && emoji.len() <= 128 =>
            {
                self.broadcast(wire::strings(616, &[uid, &theme, &emoji])?);
                return Ok(());
            }
            Message::Verify2Chat(op, emoji) if self.phase != SHOW && op == 1 && emoji.len() <= 128 => {
                let mut out = Writer::new();
                out.write_string2(uid)?.write_u8(op).write_string2(&emoji)?;
                self.broadcast(out.into_frame(616));
                return Ok(());
            }
            Message::RoomReady(ready) if self.phase == PREPARE && !self.matching => {
                if is_owner
                    && ready
                    && self.both_online()
                    && self
                        .members
                        .iter()
                        .all(|(key, member)| key == uid || member.state == 1)
                {
                    self.start_show(now);
                } else if !is_owner {
                    self.members.get_mut(uid).unwrap().state = u8::from(ready);
                }
            }
            Message::ShowReady(ready) if self.phase == SHOW => {
                self.members.get_mut(uid).unwrap().state = if ready { 3 } else { 2 };
                if self.both_online() && self.members.values().all(|member| member.state == 3) {
                    self.start_picks(now);
                }
            }
            Message::Pick(card, skip) if self.phase == PICK => {
                return self.choose_card(uid, card, skip, now)
            }
            Message::Slot(card, selected) if self.phase == SQUAD => {
                if member.candidates().any(|candidate| candidate.id == card) {
                    let mut out = Writer::new();
                    out.write_i32(card).write_bool(selected);
                    member.send(out.into_frame(636));
                }
                return Ok(());
            }
            Message::Confirm(cards, emergency) if self.phase == SQUAD => {
                let excluded = self
                    .members
                    .iter()
                    .filter(|(other, _)| other.as_str() != uid)
                    .flat_map(|(_, member)| member.selected.iter().map(|card| card.char_id.clone()))
                    .collect();
                let member = self.members.get_mut(uid).unwrap();
                if member.select(&cards, &excluded) {
                    member.send(wire::number(622, u8::from(emergency)));
                }
            }
            Message::SquadReady(ready) if self.phase == SQUAD => {
                let member = self.members.get_mut(uid).unwrap();
                if member.has_valid_squad() {
                    member.state = if ready { 6 } else { 5 };
                }
                if self.members.values().all(|member| member.state == 6) {
                    return self.start_scene(now);
                }
            }
            Message::ChooseStage(random, stage)
                if self.phase == PREPARE && !self.matching && is_owner && (0..=3).contains(&random) =>
            {
                if self.choose_stage(random, &stage).is_some() {
                    let mut out = Writer::new();
                    out.write_i8(random).write_string2(&self.stage)?;
                    if !self.verify2() {
                        self.broadcast(out.into_frame(626));
                    }
                }
            }
            Message::ChoosePos(position)
                if self.phase == PREPARE && !self.matching && is_owner && (0..=2).contains(&position) =>
            {
                self.position = position;
                let side = if position == 0 {
                    (OsRng.next_u32() % 2) as i8 + 1
                } else {
                    position
                };
                for (uid, member) in &mut self.members {
                    member.position = if uid == &self.owner { side } else { 3 - side };
                }
            }
            Message::Reverse(reverse)
                if self.phase == PREPARE
                    && is_owner
                    && !self.matching
                    && (!reverse || member.profile["stageReverseUnlocked"] == true) =>
            {
                self.reverse = reverse;
                self.broadcast(wire::number(638, u8::from(reverse)));
            }
            Message::NameCard(target) => {
                if let Some(data) = self
                    .members
                    .get(&target)
                    .and_then(|member| member.profile.get("nameCard"))
                {
                    if let Ok(body) = serde_json::to_string(data) {
                        member.send(wire::strings(632, &[&body])?);
                    }
                }
                return Ok(());
            }
            Message::Like(target)
                if self.phase == END && target != uid && self.members.contains_key(&target) =>
            {
                if !member.likes {
                    self.members.get_mut(uid).unwrap().likes = true;
                    self.broadcast(wire::strings(640, &[&target])?);
                }
            }
            Message::Continue if self.phase == END && self.both_online() => {
                let first = self.continued.insert(uid.to_owned());
                self.try_continue(now);
                if first && self.matching && self.phase == END {
                    self.status()?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.status()
    }

    pub fn battle_message(
        &mut self,
        uid: &str,
        id: u64,
        message: Message,
        now: i64,
    ) -> io::Result<()> {
        let scene = self.scenes.last_mut().ok_or_else(wire::invalid)?;
        scene.handle(uid, id, message, now)?;
        self.battle_ended();
        Ok(())
    }
}
