use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::FireworkWorkshopCommand;

crate::bindings::player_commands! {
    firework_change_animal(request: request::FireworkChangeAnimalRequest) =>
        FireworkWorkshopCommand::ChangeAnimal(request.animal);
}

pub(crate) async fn firework_save_plate_slots(
    ctx: PostContext<'_>,
    request: request::FireworkSavePlateSlotRequest,
) -> PlayerResponse {
    let Ok(slots) = serde_json::from_value(request.slots) else {
        return bad_request();
    };
    ctx.player().execute(FireworkWorkshopCommand::SaveSlots(slots)).await
}
