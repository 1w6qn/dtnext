use super::*;

impl Room {
    pub(super) fn battle_ended(&mut self) {
        if self.phase == IN_BATTLE && self.scenes.last().is_some_and(Scene::ended) {
            self.phase = END;
            self.last_presence = Instant::now();
            for member in self.members.values_mut() {
                member.state = 8;
            }
            let _ = self.status();
        }
    }

    pub(super) fn try_continue(&mut self, now: i64) {
        if self.phase != END
            || !self.both_online()
            || self.members.keys().any(|uid| !self.continued.contains(uid))
            || self
                .scenes
                .last()
                .is_some_and(|scene| !scene.delivered_all())
        {
            return;
        }
        self.created = Instant::now();
        if self.matching {
            self.pair();
            self.start_show(now);
        } else {
            self.phase = PREPARE;
            self.deadline = now + ROOM_DURATION.as_secs() as i64;
            for member in self.members.values_mut() {
                member.state = 0;
            }
        }
        let _ = self.status();
    }

    pub fn tick(&mut self, now: i64) {
        if let Some(scene) = self.scenes.last_mut() {
            scene.tick(now);
        }
        self.battle_ended();
        self.scenes.retain(|scene| !scene.expired());
        if self.verify2() && self.phase == END && self.scenes.last().is_none_or(Scene::delivered_all) {
            if self.matching {
                self.members.clear();
            } else if self.created.elapsed() >= ROOM_DURATION {
                self.expire_room();
            } else {
                self.phase = PREPARE;
                self.deadline = now + self.remaining_seconds();
                for member in self.members.values_mut() {
                    member.load(&self.mode);
                    member.state = 0;
                }
                let _ = self.status();
            }
        }
        self.try_continue(now);
        if self.phase == PICK
            && self
                .pick_deadline
                .is_some_and(|deadline| deadline <= Instant::now())
        {
            if self.take_pick(None, now) {
                let _ = self.status();
            }
        }
        if self.matching
            && self.phase < IN_BATTLE
            && self
                .preparation
                .is_some_and(|deadline| deadline <= Instant::now())
        {
            // 总倒计时可能在展示或协调中结束。沿用已选结果和当前先后手，
            // 只补齐剩余轮次，不重置已确认的上阵阵容。
            if self.phase == SHOW {
                self.start_picks(now);
            }
            while self.phase == PICK && !self.disputed.is_empty() {
                if !self.take_pick(None, now) {
                    break;
                }
            }
            let _ = self.start_scene(now);
            if self.phase != IN_BATTLE {
                self.expire_room();
            }
        } else if self.private_room_expired() {
            self.expire_room();
        }
    }

    pub(super) fn expire_room(&mut self) {
        self.broadcast(wire::number(618, 2));
        self.members.clear();
    }

    pub fn keep(&self) -> bool {
        if !self.scenes.is_empty() {
            return true;
        }
        if self.verify2() && self.matching && self.members.len() == 1 {
            return self.created.elapsed() < MATCH_TIMEOUT + IDLE_TIMEOUT;
        }
        let idle_limit = if self.verify2() && !self.matching { ROOM_DURATION } else { IDLE_TIMEOUT };
        !self.members.is_empty()
            && !(self.queue_expired()
                || (self.members.values().all(|member| member.seat.is_none())
                    && self.last_presence.elapsed() >= idle_limit)
                || (self.phase == END && self.last_presence.elapsed() >= IDLE_TIMEOUT))
    }

    pub fn remaining_seconds(&self) -> i64 {
        if self.matching && self.members.len() < 2 {
            return 0;
        }
        let remaining = if let Some(scene) = self.active_scene() {
            scene.remaining()
        } else if self.phase == END {
            IDLE_TIMEOUT.saturating_sub(self.last_presence.elapsed())
        } else if let Some(deadline) = self.preparation {
            deadline.saturating_duration_since(Instant::now())
        } else {
            ROOM_DURATION.saturating_sub(self.created.elapsed())
        };
        remaining.as_secs() as i64 + i64::from(remaining.subsec_nanos() != 0)
    }
}
