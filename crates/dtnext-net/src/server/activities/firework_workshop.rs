use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::FireworkWorkshopCommand;

pub(crate) async fn firework_change_animal(
    ctx: PostContext<'_>,
    request: request::FireworkChangeAnimalRequest,
) -> PlayerResponse {
    ctx.player().execute(FireworkWorkshopCommand::ChangeAnimal(request.animal)).await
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
