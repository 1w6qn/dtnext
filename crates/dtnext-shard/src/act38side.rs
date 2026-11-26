use dtnext_rules::act38side::{self, workshop, Action, Outcome, Unlocks};
use serde_json::{json, Value};

use super::{
    persist, response, Act38SideCommand, FireworkWorkshopCommand, ShardError, ShardResult,
    ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_act38side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            if let Some(package) = package {
                act38side::refresh(&mut player.player, package, now, None)?;
            }
            dtnext_rules::template_shop::refresh_firework_exchange(&mut player.player)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act38side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act38SideCommand,
    ) -> ShardResult {
        let action = match &command {
            Act38SideCommand::GetInfo => Action::GetInfo,
            Act38SideCommand::CompletePuzzle {
                puzzle_id,
                solution,
            } => Action::Complete {
                puzzle_id,
                solution,
            },
            Act38SideCommand::UseHint {
                puzzle_id,
                solution,
            } => Action::Hint {
                puzzle_id,
                solution,
            },
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("烟花筹委会内容包不可用"))?;
            let outcome = act38side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let body = match outcome {
                Outcome::Info {
                    puzzle_data,
                    puzzle_info_map,
                } => response::act38side_get_info_body(
                    &serde_json::to_vec(&puzzle_data).map_err(json_error)?,
                    &serde_json::to_vec(&puzzle_info_map).map_err(json_error)?,
                    delta,
                ),
                Outcome::Completed(rewards) => response::act38side_complete_puzzle_body(
                    &serde_json::to_vec(&rewards).map_err(json_error)?,
                    delta,
                ),
                Outcome::Hint(solution) => response::act38side_use_hint_body(
                    &serde_json::to_vec(&solution).map_err(json_error)?,
                    delta,
                ),
            };
            Self::tower_bytes(body)
        })
    }

    pub(super) fn firework_workshop_command(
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

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    unlocks: &Unlocks,
) -> Result<Option<Vec<u8>>, ShardError> {
    if !unlocks.workshop && unlocks.plates.is_empty() && unlocks.animals.is_empty() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    if unlocks.workshop {
        messages.push(json!({"path": "fireworkUnlock", "payload": {}}));
    }
    for plate in &unlocks.plates {
        messages.push(json!({"path": "fireworkPlateUnlock", "payload": {"plateId": plate}}));
    }
    for animal in &unlocks.animals {
        messages.push(json!({"path": "fireworkAnimalUnlock", "payload": {"animalId": animal}}));
    }
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
