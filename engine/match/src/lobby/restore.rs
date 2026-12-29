use super::*;

impl Lobby {
    pub fn validate_checkpoint(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.rooms.len() <= MAX_ROOMS && self.queue.len() <= MAX_ROOMS,
            "invalid Multiplay lobby capacity"
        );
        for (id, room) in &self.rooms {
            anyhow::ensure!(
                id == &room.id
                    && !room.members.is_empty()
                    && room.members.len() <= 2
                    && room.members.contains_key(&room.owner),
                "invalid Multiplay room membership"
            );
            anyhow::ensure!(
                room.members.values().all(|member| {
                    member
                        .confirmed
                        .is_none_or(|index| member.squads.get(index).is_some_and(Option::is_some))
                }),
                "invalid Multiplay squad confirmation"
            );
        }
        Ok(())
    }

    pub(crate) fn has_online_match(&self) -> bool {
        self.rooms.values().any(|room| {
            room.matched
                && !room.closed
                && !room.in_scene
                && room
                    .members
                    .values()
                    .any(|member| member.connection.is_some())
        })
    }

    pub(crate) fn restore_connections(
        &mut self,
        last_online: Option<Instant>,
    ) -> anyhow::Result<()> {
        self.expire_queue();
        let now = Instant::now();
        for room in self.rooms.values_mut().filter(|r| !r.in_scene && !r.closed) {
            for member in room.members.values_mut() {
                // 恢复相当于大厅连接断开：保留编队，但双方都要重新准备。
                member.ready = false;
                if room.matched && member.last_seen.is_none() {
                    let anchor = last_online
                        .ok_or_else(|| anyhow::anyhow!("missing Multiplay lobby heartbeat"))?;
                    member.last_seen = Some(anchor.min(now));
                }
            }
            // 首次 tick 之前也不能接回已超时的队伍。
            if now >= room.deadline {
                room.close();
            } else {
                room.expire_members(now);
            }
        }
        Ok(())
    }

    /// 恢复时 TCP 监听端点可能已变，排队中的首席同样会提供成房地址。
    pub fn rebind_addresses(
        &mut self,
        resolve: impl Fn(&str) -> Option<String>,
    ) -> anyhow::Result<()> {
        for address in self
            .rooms
            .values_mut()
            .map(|room| &mut room.address)
            .chain(self.queue.values_mut().map(|entry| &mut entry.address))
        {
            *address = resolve(address)
                .ok_or_else(|| anyhow::anyhow!("invalid restored Multiplay endpoint"))?;
        }
        Ok(())
    }
}
