use super::Act17SideCommand;
use dtnext_contract::encode::{body, Part};
use dtnext_rules::act17side;
use serde_json::json;

use crate::response;

activity_operation! {
    Act17Side { group_id: String, command: Act17SideCommand }
    [OP_ACT17SIDE, "愚人号内容包不可用"] |player, package, uid, now| {
        let group_id = group_id.as_str();
        let outcome = act17side::apply(&mut player.player, package, now, group_id, command)?;
        let delta = player.take_delta_part();
        let response = if let Some(items) = outcome.items {
            let items = serde_json::to_vec(&items)?;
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
        Ok(response)
    }
}
