use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::resources::{BuildingTables, ShardResources};
use crate::commit::PlayerRequest;
use crate::{anyhow_to_shard, PlayerWorker, ShardError, ShardResult};

pub(super) fn is_stationed_instance(player: &mut PlayerState, target: i64) -> bool {
    player
        .object_rows(&["building", "roomSlots"])
        .is_some_and(|mut rooms| {
            rooms.any(|(_, room)| {
                let Some(serde_json::Value::Array(ids)) = room.get_value("charInstIds") else {
                    return false;
                };
                ids.iter().any(|id| id.as_i64() == Some(target))
            })
        })
}

pub(super) fn batch_push(path: &str, num: usize) -> Option<Vec<u8>> {
    (num > 0).then(|| {
        serde_json::json!([{"path":path,"payload":{"num":num}}])
            .to_string()
            .into_bytes()
    })
}

pub(super) fn assist_favor_push(ids: impl IntoIterator<Item = i64>) -> Option<Vec<u8>> {
    let messages: Vec<_> = ids
        .into_iter()
        .map(|id| {
            serde_json::json!({
                "path":"buildingAssistFullFavor","payload":{"charInstId":id},
            })
        })
        .collect();
    (!messages.is_empty()).then(|| serde_json::Value::Array(messages).to_string().into_bytes())
}

pub(super) fn initialize_current_building_skill_scope(
    player: &mut PlayerState,
    resources: &ShardResources,
    now: i64,
) -> Result<(), ShardError> {
    if resources.package.is_none() {
        return Ok(());
    }
    dtnext_rules::building_timeline::tick_elapsed(
        player,
        resources.building_tick(),
        now,
        dtnext_rules::building_timeline::CURRENT_VERSION,
    )
    .map(|_| ())
    .map_err(anyhow_to_shard)
}

impl PlayerRequest<'_> {
    pub(super) fn commit_building_scope(
        self,
        scope_inst: Option<i64>,
        action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let now = self.now();
        self.commit_with(move |receipt, staged, package| {
            if scope_inst.is_some_and(|id| !is_stationed_instance(&mut staged.player, id))
                || package.is_none()
            {
                return action(staged, package);
            }

            let original = staged.player.fork();
            initialize_current_building_skill_scope(&mut staged.player, receipt.resources(), now)?;
            let after_tick = staged.player.version();
            let reply = action(staged, package)?;
            // 业务未改变状态时，撤销单独的基建结算并按原状态重新生成回包。
            if after_tick != original.version() && staged.player.version() == after_tick {
                staged.player = original;
                return action(staged, package);
            }
            Ok(reply)
        })
    }

    pub(super) fn commit_building(
        self,
        action: impl FnOnce(&mut PlayerWorker, &BuildingTables) -> ShardResult,
    ) -> ShardResult {
        self.commit_with(|receipt, player, _| action(player, &receipt.resources().building))
    }

    pub(super) fn commit_timed_building(
        self,
        action: impl FnOnce(&mut PlayerWorker, &BuildingTables) -> ShardResult,
    ) -> ShardResult {
        let now = self.now();
        self.commit_events_with(move |receipt, staged, _| {
            let resources = receipt.resources();
            initialize_current_building_skill_scope(&mut staged.player, resources, now)?;
            action(staged, &resources.building)
        })
    }
}
