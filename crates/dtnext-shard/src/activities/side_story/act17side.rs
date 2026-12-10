use crate::player_ops::side_story::Act17SideCommand;
use dtnext_contract::encode::{body, Part};
use dtnext_rules::act17side;
use serde_json::json;

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn act17side_command(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        command: Act17SideCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT17SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("愚人号内容包不可用"))?;
            let outcome = act17side::apply(&mut player.player, package, now, group_id, command)?;
            let delta = player.take_delta_part();
            let response = if let Some(items) = outcome.items {
                let items = serde_json::to_vec(&items)
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                response::deep_sea_treasure_body(&items, delta.as_bytes())
            } else {
                let push = outcome.landmark.map(|landmark| {
                    json!([{"path": "deepSeaLandmark", "payload": {"landmarkId": landmark}}])
                        .to_string()
                });
                body(&[
                    (
                        "pushMessage",
                        Part::OptionalJson(push.as_deref().map(str::as_bytes)),
                    ),
                    ("playerDataDelta", Part::Delta(delta.as_bytes())),
                ])
            };
            Self::tower_bytes(response)
        })
    }

    pub(crate) fn refresh_act17side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT17SIDE, act17side::refresh)
    }
}
