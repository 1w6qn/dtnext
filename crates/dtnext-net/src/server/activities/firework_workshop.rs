use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::FireworkWorkshopCommand;

crate::bindings::player_commands! {
    firework_change_animal(request: request::FireworkChangeAnimalRequest) =>
        FireworkWorkshopCommand::ChangeAnimal(request.animal);
    firework_save_plate_slots(request: request::FireworkSavePlateSlotRequest) prepare {
        let Ok(slots) = serde_json::from_value(request.slots) else {
            return bad_request();
        };
    } => FireworkWorkshopCommand::SaveSlots(slots);
}
