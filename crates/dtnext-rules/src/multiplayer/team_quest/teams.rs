use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::reset::latest_game_day_start;

#[derive(Clone, Serialize, Deserialize)]
pub struct Member {
    pub uid: String,
    leave_at: i64,
}

#[derive(Serialize, Deserialize)]
pub struct Team {
    pub code: String,
    pub members: Vec<Member>,
}

impl Team {
    pub fn new(code: String, uid: &str) -> Self {
        let mut team = Self {
            code,
            members: Vec::new(),
        };
        team.add(uid);
        team
    }

    pub fn expire_departures(&mut self, now: i64) {
        self.members
            .retain(|member| member.leave_at == 0 || member.leave_at > now);
    }

    pub fn has_member(&self, uid: &str) -> bool {
        self.members.iter().any(|member| member.uid == uid)
    }

    pub fn add(&mut self, uid: &str) {
        self.members.push(Member {
            uid: uid.to_owned(),
            leave_at: 0,
        });
    }

    pub fn leave(&mut self, uid: &str, now: i64, operate: i64) -> i64 {
        if self.members.len() <= 1 {
            return if operate == 0 { 0 } else { 2 };
        }
        let Some(member) = self.members.iter_mut().find(|member| member.uid == uid) else {
            return 2;
        };
        match operate {
            0 => member.leave_at = 0,
            1 if member.leave_at == 0 => {
                member.leave_at = latest_game_day_start(now).saturating_add(86_400);
            }
            1 => {}
            _ => return 2,
        }
        0
    }

    fn leave_at(&self, uid: &str) -> i64 {
        self.members
            .iter()
            .find(|member| member.uid == uid)
            .map_or(0, |member| member.leave_at)
    }

    pub fn player_view(&self, uid: &str) -> Value {
        let member: Vec<_> = self
            .members
            .iter()
            .map(|member| member.uid.as_str())
            .collect();
        json!({"teamId": self.code, "member": member, "leaveTs": self.leave_at(uid)})
    }

    pub fn public_view(&self, uid: &str) -> Value {
        let in_team = self.members.len() > 1;
        let leave_ts = if in_team { self.leave_at(uid) } else { 0 };
        json!({"inTeam": in_team, "leaveTs": leave_ts})
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Inbox {
    pub closed: bool,
    pub unread: bool,
    next_index: i32,
    pub invitations: Vec<Invitation>,
}

#[derive(Serialize, Deserialize)]
pub struct Invitation {
    pub from: String,
    pub code: String,
    index: i32,
    timestamp: i64,
}

impl Inbox {
    pub fn add(&mut self, from: &str, code: &str, now: i64) -> bool {
        if self
            .invitations
            .iter()
            .any(|row| row.from == from && row.code == code)
        {
            return false;
        }
        self.invitations.retain(|row| row.from != from);
        if self.invitations.len() == 50 {
            self.invitations.remove(0);
        }
        let Some(next) = self.next_index.checked_add(1) else { return false; };
        self.next_index = next;
        self.invitations.push(Invitation {
            from: from.to_owned(),
            code: code.to_owned(),
            index: self.next_index,
            timestamp: now,
        });
        self.unread = true;
        true
    }

    pub fn take(&mut self, from: &str, index: i64) -> Option<Invitation> {
        let position = self.invitations.iter().position(|row| row.from == from && i64::from(row.index) == index)?;
        let invitation = self.invitations.remove(position);
        self.unread &= !self.invitations.is_empty();
        Some(invitation)
    }

    pub fn view(&self) -> Value {
        let invitations: Vec<_> = self.invitations.iter().map(|row| {
            json!({"uid": row.from, "idx": row.index, "ts": row.timestamp, "msg": [row.code]})
        }).collect();
        json!({"closeAccept": self.closed, "newInvite": self.unread, "inviteList": invitations})
    }
}
