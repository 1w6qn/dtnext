use super::*;

impl Room {
    pub fn team_info(&self, uid: &str) -> Value {
        let Some(member) = self.members.get(uid) else {
            return Value::Null;
        };
        json!({"teamId":self.id,"serverAddress":self.address,"serverToken":member.token,"modeId":self.mode.mode_id})
    }

    pub(super) fn scene_info(&self, uid: &str) -> SceneInfo {
        match (self.game.as_ref(), self.members.get(uid)) {
            (Some(game), Some(member)) => SceneInfo {
                scene_id: game.id.clone(),
                address: self.address.clone(),
                token: member.scene_token.clone(),
            },
            _ => SceneInfo::default(),
        }
    }

    fn team_status(&self, uid: &str) -> TeamStatus {
        let players = self
            .members
            .iter()
            .map(|(uid, member)| {
                let player = member.player(uid, false);
                TeamPlayer {
                    uid: uid.clone(),
                    nickname: player.nickname,
                    avatar_type: player.avatar_type,
                    avatar_id: player.avatar_id,
                    secretary: player.secretary,
                    secretary_skin: player.secretary_skin,
                    secretary_skin_sp: player.secretary_skin_sp,
                    state: if member.battle.is_some() { 2 } else { 1 },
                    conn_leave: member.team_lost_at.is_some(),
                    join_ts: member.joined,
                }
            })
            .collect();
        let (state, deadline, npc_ids) = match &self.game {
            Some(game) => (
                if game.phase == Phase::Finish { 4 } else { 3 },
                game.deadline,
                game.npcs(),
            ),
            None => (1, self.deadline, Vec::new()),
        };
        TeamStatus {
            state,
            owner: self.owner.clone(),
            end_ts: wire_deadline(deadline),
            stage_id: self.mode.stage_id.clone(),
            mode_id: self.mode.mode_id.clone(),
            players,
            npc_ids,
            scene: self.scene_info(uid),
            allow_npc: self.allow_npc,
        }
    }

    pub fn broadcast_team(&self) {
        for (uid, member) in &self.members {
            send(
                &member.team,
                ServerMessage::TeamStatus(self.team_status(uid)),
            );
        }
    }

    pub fn attach_team(&mut self, uid: &str, token: &str, id: u64, tx: Sender) -> bool {
        if self.close_reason.is_some() {
            return false;
        }
        let Some(member) = self.members.get_mut(uid) else {
            return false;
        };
        if member.token != token {
            return false;
        }
        member.team = Some((id, tx));
        member.team_lost_at = None;
        send(
            &member.team,
            ServerMessage::TeamJoin {
                code: 0,
                reason: String::new(),
                time: wire_now(),
            },
        );
        self.broadcast_team();
        true
    }

    pub fn attach_scene(
        &mut self,
        uid: &str,
        scene: &str,
        token: &str,
        id: u64,
        tx: Sender,
    ) -> bool {
        if self.scene_id() != Some(scene) || !self.valid_scene_member(uid) {
            return false;
        }
        let Some(member) = self.members.get_mut(uid) else {
            return false;
        };
        if member.scene_token != token {
            return false;
        }
        member.battle = Some((id, tx));
        member.battle_lost_at = None;
        let new_token = member.scene_token.clone();
        let game = self.game.as_mut().expect("known scene");
        game.seats.get_mut(uid).expect("known member").entered = true;
        let players = game
            .seats
            .iter()
            .filter_map(|(uid, seat)| {
                self.members
                    .get(uid)
                    .map(|member| member.player(uid, seat.standing.shield == 2))
            })
            .collect();
        let channel = &self.members[uid].battle;
        send(
            channel,
            ServerMessage::Join(Join {
                code: 0,
                now_ts: wire_now(),
                scene_create_ts: game.created,
                new_token,
                stage_id: self.mode.stage_id.clone(),
                stage_seed: game.stage_seed,
                players,
                npc_ids: game.npcs(),
            }),
        );
        if game.phase != Phase::Loading {
            send(
                channel,
                ServerMessage::ClientState(game.client_state(uid, self.mode.select_final_seconds)),
            );
        }
        self.broadcast_team();
        true
    }

    pub fn disconnect(&mut self, uid: &str, id: u64, battle: bool) {
        let Some(member) = self.members.get_mut(uid) else {
            return;
        };
        let connection = if battle {
            &mut member.battle
        } else {
            &mut member.team
        };
        if connection
            .as_ref()
            .is_some_and(|(current, _)| *current == id)
        {
            *connection = None;
            if battle {
                member.battle_lost_at = Some(Instant::now());
            } else {
                member.team_lost_at = Some(Instant::now());
            }
            self.broadcast_team();
        }
    }
}
