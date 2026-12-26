use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::{request, response};
use dtnext_rules::act38side::workshop;
use dtnext_shard::player_ops::side_story::FIREWORK_WORKSHOP_UPDATE;
use dtnext_shard::PlayerUpdate;

crate::bindings::player_commands! {
    firework_change_animal(request: request::FireworkChangeAnimalRequest) =>
        PlayerUpdate::new(FIREWORK_WORKSHOP_UPDATE, workshop::change_animal, |animal, delta| {
            Ok(response::firework_change_animal_body(&serde_json::to_vec(&animal)?, delta))
        }).bind(request.animal);
    firework_save_plate_slots(request: request::FireworkSavePlateSlotRequest) prepare {
        let Ok(slots) = serde_json::from_value(request.slots) else {
            return bad_request();
        };
    } => PlayerUpdate::new(FIREWORK_WORKSHOP_UPDATE, workshop::save_slots, |(), delta| {
        Ok(response::firework_save_plate_slots_body(delta))
    }).bind(slots);
}
