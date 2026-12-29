use super::notices::golden_char_frame;
use super::*;

// 队伍和场景使用不同的 serverId。重连时旧连接可能尚未退出。
pub(super) type Subscriptions = Mutex<BTreeMap<String, SceneSubscribers>>;

pub(super) struct SceneSubscribers {
    members: BTreeMap<String, usize>,
    notices: broadcast::Sender<PeerSceneNotice>,
}

impl Default for SceneSubscribers {
    fn default() -> Self {
        Self {
            members: BTreeMap::new(),
            notices: broadcast::channel(64).0,
        }
    }
}

#[derive(Clone)]
pub(super) struct PeerSceneNotice {
    pub(super) uid: String,
    pub(super) round: i64,
    pub(super) frame: Frame,
}

pub(super) async fn next_solo_edit(receiver: &mut Option<broadcast::Receiver<String>>, uid: &str) {
    while let Some(rx) = receiver.as_mut() {
        match rx.recv().await {
            Ok(player) if player != uid => continue,
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return,
            Err(broadcast::error::RecvError::Closed) => *receiver = None,
        }
    }
}

pub(super) async fn next_peer_notice(
    receiver: &mut Option<broadcast::Receiver<PeerSceneNotice>>,
) -> Option<PeerSceneNotice> {
    loop {
        match receiver.as_mut()?.recv().await {
            Ok(notice) => return Some(notice),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => {
                *receiver = None;
                return None;
            }
        }
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if !self.subscribed {
            return;
        }
        let mut rooms = self.subscriptions.lock().unwrap();
        if let Some(members) = rooms.get_mut(self.join.server_id) {
            if let Some(count) = members.members.get_mut(self.join.uid) {
                *count -= 1;
                if *count == 0 {
                    members.members.remove(self.join.uid);
                }
            }
            if members.members.is_empty() {
                rooms.remove(self.join.server_id);
            }
        }
    }
}

impl Ticket<'_> {
    pub(super) fn subscribe(&mut self) {
        if self.cooperative {
            let mut rooms = self.subscriptions.lock().unwrap();
            let members = rooms.entry(self.join.server_id.to_owned()).or_default();
            *members.members.entry(self.join.uid.to_owned()).or_default() += 1;
            self.subscribed = true;
        }
    }

    pub(super) fn notice_receiver(&self) -> Option<broadcast::Receiver<PeerSceneNotice>> {
        if self.team || !self.cooperative || self.legacy_season {
            return None;
        }
        self.subscriptions
            .lock()
            .unwrap()
            .get(self.join.server_id)
            .map(|row| row.notices.subscribe())
    }

    pub(super) async fn send_golden_chars<W: tokio::io::AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
        updated: &mut Value,
        round: i64,
    ) -> io::Result<()> {
        let events = updated
            .as_object_mut()
            .and_then(|row| row.remove("goldenCharBroadcasts"));
        if self.legacy_season || self.team {
            return Ok(());
        }
        for event in events
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(frame) = golden_char_frame(event)? {
                self.share_scene_notice(round, &frame);
                // Consume real promotions before projecting the new board holdings.
                send(writer, frame).await?;
            }
        }
        Ok(())
    }

    pub(super) fn share_scene_notice(&self, round: i64, frame: &Frame) {
        if self.team || !self.cooperative || self.legacy_season {
            return;
        }
        if let Some(row) = self.subscriptions.lock().unwrap().get(self.join.server_id) {
            let _ = row.notices.send(PeerSceneNotice {
                uid: self.join.uid.to_owned(),
                round,
                frame: frame.clone(),
            });
        }
    }

    pub(super) fn update_connections(&self, view: &mut Value) -> bool {
        let Some(seats) = view.get_mut("seats").and_then(Value::as_array_mut) else {
            return false;
        };
        let rooms = self.subscriptions.lock().unwrap();
        let Some(members) = rooms.get(self.join.server_id) else {
            return false;
        };
        let mut changed = false;
        for seat in seats {
            let state = if members.members.contains_key(string(seat, "uid")) {
                connection_state::ONLINE
            } else {
                connection_state::OFFLINE
            };
            if seat["connectionState"].as_i64() != Some(i64::from(state)) {
                seat["connectionState"] = json!(state);
                changed = true;
            }
        }
        changed
    }
}
