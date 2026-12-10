use crate::player_ops::team_quest::TeamQuestCommand;
use std::{collections::BTreeMap, path::Path, sync::Mutex};

use dtnext_rules::team_quest::{
    Content,
    teams::{Inbox, Team},
};
use rand::{Rng, rngs::OsRng};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{ShardError, anyhow_to_shard};

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(super) struct Progress {
    pub stats: [i64; 9],
    pub share: [i64; 6],
}

impl Progress {
    fn add(&mut self, other: Self) {
        for (total, value) in self.stats.iter_mut().zip(other.stats) {
            *total = total.saturating_add(value);
        }
        for (total, value) in self.share.iter_mut().zip(other.share) {
            *total = total.saturating_add(value);
        }
    }
}

pub(super) struct Personal {
    pub progress: Progress,
    pub imported_closed: bool,
    pub applied_invite: Option<i64>,
}

#[derive(serde::Deserialize, Serialize)]
struct InviteDecision {
    from: String,
    operate: i64,
    result: i64,
}

pub(super) struct Outcome {
    pub result: i64,
    pub invite: Option<i64>,
}

pub(super) struct View {
    pub team: Value,
    pub inbox: Value,
    pub progress: Progress,
    pub outcome: Outcome,
}

/// 小队、成员索引、邀请和进度在分片间共享一个事务写入点。
pub(crate) struct Journal {
    store: Option<dtnext_store::AuxStore>,
    memory: Mutex<BTreeMap<String, Vec<u8>>>,
}

struct Transaction<'a> {
    store: Option<&'a dtnext_store::AuxStore>,
    memory: &'a mut BTreeMap<String, Vec<u8>>,
    changes: BTreeMap<String, Option<Vec<u8>>>,
    activity: &'a str,
}

impl Transaction<'_> {
    fn key(&self, family: &str, id: &str) -> String {
        format!("{}:{family}:{id}", self.activity)
    }

    fn get<T: DeserializeOwned + 'static>(&self, family: &str, id: &str) -> Result<Option<T>, ShardError> {
        let key = self.key(family, id);
        let bytes = match self.changes.get(&key) {
            Some(value) => value.clone(),
            None => match self.store {
                Some(store) => store.aux_get(&key).map_err(anyhow_to_shard)?,
                None => self.memory.get(&key).cloned(),
            },
        };
        bytes
            .as_deref()
            .map(dtnext_json::from_slice)
            .transpose()
            .map_err(super::json_error)
    }

    fn set(&mut self, family: &str, id: &str, value: &impl Serialize) -> Result<(), ShardError> {
        let key = self.key(family, id);
        let bytes = serde_json::to_vec(value).map_err(super::json_error)?;
        self.changes.insert(key, Some(bytes));
        Ok(())
    }

    fn remove(&mut self, family: &str, id: &str) {
        let key = self.key(family, id);
        self.changes.insert(key, None);
    }

    fn commit(self) -> Result<(), ShardError> {
        if self.changes.is_empty() {
            return Ok(());
        }
        if let Some(store) = self.store {
            let mut writes = Vec::new();
            let mut deletes = Vec::new();
            for (key, value) in self.changes {
                match value {
                    Some(value) => writes.push((key, value)),
                    None => deletes.push(key),
                }
            }
            store
                .aux_apply_durable(&writes, &deletes)
                .map_err(anyhow_to_shard)?;
        } else {
            for (key, value) in self.changes {
                match value {
                    Some(value) => {
                        self.memory.insert(key, value);
                    }
                    None => {
                        self.memory.remove(&key);
                    }
                }
            }
        }
        Ok(())
    }

    fn team(&self, code: &str, now: i64) -> Result<Option<Team>, ShardError> {
        let mut team: Option<Team> = self.get("team", code)?;
        if let Some(team) = team.as_mut() {
            team.expire_departures(now);
        }
        Ok(team.filter(|team| !team.members.is_empty()))
    }

    fn current_team(&self, uid: &str, now: i64) -> Result<Option<Team>, ShardError> {
        let Some(code) = self.get::<String>("member", uid)? else {
            return Ok(None);
        };
        Ok(self.team(&code, now)?.filter(|team| team.has_member(uid)))
    }

    fn ensure_team(&mut self, uid: &str, now: i64) -> Result<Team, ShardError> {
        if let Some(team) = self.current_team(uid, now)? {
            return Ok(team);
        }
        const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        for _ in 0..8 {
            let code: String = (0..14)
                .map(|_| char::from(ALPHABET[OsRng.gen_range(0..ALPHABET.len())]))
                .collect();
            if self.get::<Team>("team", &code)?.is_none() {
                let team = Team::new(code, uid);
                self.set("team", &team.code, &team)?;
                self.set("member", uid, &team.code)?;
                return Ok(team);
            }
        }
        Err(ShardError::unavailable("共竞目标组队码暂不可用"))
    }

    fn join(
        &mut self,
        team: &mut Team,
        uid: &str,
        code: &str,
        capacity: usize,
        now: i64,
    ) -> Result<i64, ShardError> {
        if team.code == code {
            return Ok(if team.members.len() > 1 { 0 } else { 3 });
        }
        if team.members.len() > 1 {
            return Ok(6);
        }
        let Some(mut destination) = self.team(code, now)? else {
            return Ok(4);
        };
        if destination.members.len() >= capacity {
            return Ok(5);
        }
        destination.add(uid);
        self.set("team", code, &destination)?;
        self.set("member", uid, &destination.code)?;
        self.remove("team", &team.code);
        *team = destination;
        Ok(0)
    }

    fn inbox(&self, uid: &str, now: i64) -> Result<Inbox, ShardError> {
        let mut inbox: Inbox = self.get("invite", uid)?.unwrap_or_default();
        let mut valid = Vec::new();
        for row in inbox.invitations {
            if self
                .team(&row.code, now)?
                .is_some_and(|team| team.has_member(&row.from))
            {
                valid.push(row);
            }
        }
        inbox.invitations = valid;
        inbox.unread &= !inbox.invitations.is_empty();
        Ok(inbox)
    }

    fn process_invite(
        &mut self,
        uid: &str,
        team: &Team,
        inbox: &mut Inbox,
        from: &str,
        index: i64,
        operate: i64,
        can_accept: bool,
        capacity: usize,
        now: i64,
    ) -> Result<Outcome, ShardError> {
        let key = format!("{uid}:{index}");
        if let Some(decision) = self.get::<InviteDecision>("decision", &key)? {
            return Ok(if decision.from == from && decision.operate == operate {
                Outcome { result: decision.result, invite: Some(index) }
            } else {
                Outcome { result: 2, invite: None }
            });
        }
        let Some(invitation) = inbox.take(from, index) else {
            return Ok(Outcome { result: 2, invite: None });
        };
        let valid = operate == 0 || (can_accept && team.members.len() == 1
            && self.team(&invitation.code, now)?.is_some_and(|other| {
                other.has_member(from) && other.members.len() < capacity
            }));
        let result = if valid { 0 } else { 2 };
        self.set("invite", uid, inbox)?;
        self.set("decision", &key, &InviteDecision { from: from.to_owned(), operate, result })?;
        Ok(Outcome { result, invite: Some(index) })
    }

    fn send_invite(
        &mut self,
        team: &Team,
        uid: &str,
        target: &str,
        is_friend: bool,
        capacity: usize,
        now: i64,
    ) -> Result<i64, ShardError> {
        if uid == target || !is_friend {
            return Ok(3);
        }
        if team.members.len() >= capacity
            || self
                .current_team(target, now)?
                .is_some_and(|team| team.members.len() > 1)
        {
            return Ok(2);
        }
        let mut inbox = self.inbox(target, now)?;
        if inbox.closed {
            return Ok(3);
        }
        if !inbox.add(uid, &team.code, now) {
            return Ok(1);
        }
        self.set("invite", target, &inbox)?;
        Ok(0)
    }
}

impl Journal {
    pub(crate) fn open(log_dir: Option<&Path>) -> anyhow::Result<Self> {
        let store = log_dir
            .map(|dir| {
                std::fs::create_dir_all(dir)?;
                dtnext_store::AuxStore::open(&dir.join("team-quest.redb"), 8 * 1024 * 1024)
            })
            .transpose()?;
        Ok(Self {
            store,
            memory: Mutex::new(BTreeMap::new()),
        })
    }

    pub(super) fn is_durable(&self) -> bool {
        self.store.is_some()
    }

    fn transact<T>(
        &self,
        activity: &str,
        action: impl FnOnce(&mut Transaction<'_>) -> Result<T, ShardError>,
    ) -> Result<T, ShardError> {
        let mut memory = self
            .memory
            .lock()
            .map_err(|_| ShardError::unavailable("共竞目标小队状态暂不可用"))?;
        let mut transaction = Transaction {
            store: self.store.as_ref(),
            memory: &mut memory,
            changes: BTreeMap::new(),
            activity,
        };
        let result = action(&mut transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    pub(super) fn public_view(
        &self,
        activity: &str,
        uid: &str,
        now: i64,
    ) -> Result<Value, ShardError> {
        self.transact(activity, |tx| {
            Ok(tx.current_team(uid, now)?.map_or_else(
                || json!({"inTeam": false, "leaveTs": 0}),
                |team| team.public_view(uid),
            ))
        })
    }

    pub(super) fn acknowledge_invite(&self, activity: &str, uid: &str, index: i64) -> Result<(), ShardError> {
        self.transact(activity, |tx| {
            tx.remove("decision", &format!("{uid}:{index}"));
            Ok(())
        })
    }

    pub(super) fn update<T>(
        &self,
        content: &Content,
        uid: &str,
        now: i64,
        personal: Personal,
        command: &TeamQuestCommand,
        prepare: impl FnOnce(View) -> Result<T, ShardError>,
    ) -> Result<T, ShardError> {
        self.transact(&content.id, |tx| {
            let mut team = tx.ensure_team(uid, now)?;
            let mut inbox = tx.inbox(uid, now)?;
            let existing: Option<Inbox> = tx.get("invite", uid)?;
            if existing.is_none() {
                inbox.closed = personal.imported_closed;
                if personal.imported_closed {
                    tx.set("invite", uid, &inbox)?;
                }
            }
            let mut processed_invite = None;
            let result = match command {
                TeamQuestCommand::Join { team_id }
                    if team_id.len() == 14
                        && team_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) =>
                {
                    tx.join(
                        &mut team,
                        uid,
                        &team_id.to_ascii_lowercase(),
                        content.capacity,
                        now,
                    )?
                }
                TeamQuestCommand::Join { .. } => 4,
                TeamQuestCommand::Leave { operate } => {
                    let result = team.leave(uid, now, *operate);
                    if result == 0 && team.members.len() > 1 {
                        tx.set("team", &team.code, &team)?;
                    }
                    result
                }
                TeamQuestCommand::SendInvite { to_uid, is_friend } => {
                    tx.send_invite(&team, uid, to_uid, *is_friend, content.capacity, now)?
                }
                TeamQuestCommand::ProcessInvite {
                    from_uid,
                    from_idx,
                    operate,
                    can_accept,
                } => {
                    // 上次若在个人 WAL 同步后、清除共享回执前退出，按个人标记补确认。
                    if let Some(previous) = personal.applied_invite {
                        let key = format!("{uid}:{previous}");
                        if tx.get::<InviteDecision>("decision", &key)?.is_some() {
                            tx.remove("decision", &key);
                        }
                    }
                    let outcome = tx.process_invite(
                        uid, &team, &mut inbox, from_uid, *from_idx, *operate, *can_accept,
                        content.capacity, now,
                    )?;
                    processed_invite = outcome.invite;
                    outcome.result
                }
                TeamQuestCommand::RefreshInvites => {
                    if inbox.unread {
                        inbox.unread = false;
                        tx.set("invite", uid, &inbox)?;
                    }
                    0
                }
                TeamQuestCommand::SwitchInvite { operate } if matches!(operate, 0 | 1) => {
                    inbox.closed = *operate == 0;
                    tx.set("invite", uid, &inbox)?;
                    0
                }
                TeamQuestCommand::SwitchInvite { .. } => 2,
                _ => 0,
            };
            if tx.get::<Progress>("progress", uid)?.unwrap_or_default() != personal.progress {
                tx.set("progress", uid, &personal.progress)?;
            }
            let mut progress = personal.progress;
            for member in team.members.iter().filter(|member| member.uid != uid) {
                progress.add(
                    tx.get::<Progress>("progress", &member.uid)?
                        .unwrap_or_default(),
                );
            }
            prepare(View {
                team: team.player_view(uid),
                inbox: inbox.view(),
                progress,
                outcome: Outcome { result, invite: processed_invite },
            })
        })
    }
}
