use crate::player_ops::side_story::FireworkWorkshopCommand;
use dtnext_rules::act38side::{self, workshop, Unlocks};
use serde_json::json;

use crate::{
    persist, response, ShardError, ShardResult,
    ShardWorker,
};

impl ShardWorker {
    pub(crate) fn refresh_act38side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            if let Some(package) = package {
                act38side::refresh(&mut player.player, package, now, None)?;
            }
            dtnext_rules::template_shop::refresh_firework_exchange(&mut player.player)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(crate) fn firework_workshop_command(
        &mut self,
        uid: &str,
        now: i64,
        command: FireworkWorkshopCommand,
    ) -> ShardResult {
        let action = match &command {
            FireworkWorkshopCommand::ChangeAnimal(animal) => workshop::Action::ChangeAnimal(animal),
            FireworkWorkshopCommand::SaveSlots(slots) => workshop::Action::SaveSlots(slots),
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("烟花装配工坊内容包不可用"))?;
            workshop::apply(&mut player.player, package, now, action)?;
            let delta = player.take_delta_part();
            let body = match &command {
                FireworkWorkshopCommand::ChangeAnimal(animal) => {
                    let animal = serde_json::to_vec(animal).map_err(json_error)?;
                    response::firework_change_animal_body(&animal, delta.as_bytes())
                }
                FireworkWorkshopCommand::SaveSlots(_) => {
                    response::firework_save_plate_slots_body(delta.as_bytes())
                }
            };
            Self::tower_bytes(body)
        })
    }
}

pub(crate) fn with_unlock_push(
    push: Option<Vec<u8>>,
    unlocks: &Unlocks,
) -> Result<Option<Vec<u8>>, ShardError> {
    if !unlocks.workshop && unlocks.plates.is_empty() && unlocks.animals.is_empty() {
        return Ok(push);
    }
    let mut messages = Vec::new();
    if unlocks.workshop {
        messages.push(json!({"path": "fireworkUnlock", "payload": {}}));
    }
    for plate in &unlocks.plates {
        messages.push(json!({"path": "fireworkPlateUnlock", "payload": {"plateId": plate}}));
    }
    for animal in &unlocks.animals {
        messages.push(json!({"path": "fireworkAnimalUnlock", "payload": {"animalId": animal}}));
    }
    crate::activities::push::append_encoded(push, messages)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
