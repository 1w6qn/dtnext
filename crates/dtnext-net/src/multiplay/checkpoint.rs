use super::{
    room::{Room, Seat},
    Lobby,
};
use crate::autochess::codec::Frame;
use dtnext_match::{lobby::Lobby as DomainLobby, Battle, Delivery};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, io};

#[derive(Serialize)]
struct View<'a> {
    version: u32,
    lobby: &'a DomainLobby,
    battles: &'a BTreeMap<String, Battle>,
    rooms: &'a BTreeMap<String, Room>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    lobby: DomainLobby,
    battles: BTreeMap<String, Battle>,
    rooms: BTreeMap<String, Room>,
}
pub(super) fn restore(lobby: &mut Lobby) -> anyhow::Result<()> {
    let Some(bytes) = lobby.runtime.battles.load_checkpoint()? else {
        return Ok(());
    };
    let mut snapshot: Snapshot = dtnext_json::from_slice(&bytes)?;
    anyhow::ensure!(
        snapshot.version == 1 && snapshot.rooms.len() <= 1024,
        "incompatible Multiplay checkpoint"
    );
    snapshot.lobby.validate_checkpoint()?;
    let mut scene_ids = std::collections::BTreeSet::new();
    for (id, room) in &snapshot.rooms {
        let domain = snapshot
            .lobby
            .rooms()
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("missing Multiplay room authority"))?;
        anyhow::ensure!(
            domain.in_scene() == room.scene.is_some(),
            "inconsistent Multiplay room phase"
        );
        if let Some(scene) = &room.scene {
            anyhow::ensure!(
                scene_ids.insert(&scene.id),
                "duplicate Multiplay scene projection"
            );
            let battle = snapshot
                .battles
                .get(&scene.id)
                .ok_or_else(|| anyhow::anyhow!("missing Multiplay battle authority"))?;
            scene.validate_checkpoint(battle)?;
        }
    }
    anyhow::ensure!(
        snapshot
            .lobby
            .rooms()
            .iter()
            .all(|(id, room)| !room.in_scene() || snapshot.rooms.contains_key(id)),
        "missing Multiplay battle projection"
    );
    lobby
        .runtime
        .battles
        .restore_connections(&mut snapshot.lobby)?;
    lobby.runtime.battles.restore_scenes(snapshot.battles)?;
    lobby.runtime.lobby = snapshot.lobby;
    lobby.rooms = snapshot.rooms;
    lobby.digest = Some(Sha256::digest(&bytes).into());
    Ok(())
}
pub(super) fn save(lobby: &mut Lobby, completed: Option<&Delivery>) -> io::Result<()> {
    let bytes = serde_json::to_vec(&View {
        version: 1,
        lobby: &lobby.runtime.lobby,
        battles: lobby.runtime.battles.scenes(),
        rooms: &lobby.rooms,
    })
    .map_err(io::Error::other)?;
    let digest = Sha256::digest(&bytes).into();
    let changed = lobby.digest != Some(digest) || completed.is_some();
    lobby
        .runtime
        .battles
        .save_checkpoint(changed.then_some(bytes), completed, &lobby.runtime.lobby)
        .map_err(io::Error::other)?;
    lobby.digest = Some(digest);
    Ok(())
}
thread_local! {
    static DEFERRED: RefCell<Option<Vec<(Seat, Frame)>>> = const { RefCell::new(None) };
}
pub(super) struct Deferred(bool);
impl Deferred {
    pub fn begin(enabled: bool) -> Self {
        if enabled {
            DEFERRED.with(|pending| *pending.borrow_mut() = Some(Vec::new()));
        }
        Self(enabled)
    }

    pub fn publish(self) {
        if !self.0 {
            return;
        }
        for (seat, frame) in
            DEFERRED.with(|pending| pending.borrow_mut().take().unwrap_or_default())
        {
            let _ = seat.send(frame);
        }
    }
}
impl Drop for Deferred {
    fn drop(&mut self) {
        if self.0 {
            DEFERRED.with(|pending| {
                pending.borrow_mut().take();
            });
        }
    }
}
pub(super) fn buffer(seat: &Seat, frame: Frame) -> Option<Frame> {
    DEFERRED.with(|pending| {
        let mut pending = pending.borrow_mut();
        if let Some(pending) = pending.as_mut() {
            pending.push((seat.clone(), frame));
            None
        } else {
            Some(frame)
        }
    })
}
