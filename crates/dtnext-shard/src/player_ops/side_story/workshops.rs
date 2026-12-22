mod act38side {
    use super::FireworkWorkshopCommand;
    use dtnext_rules::act38side::{self, workshop};

    use crate::{persist, response, ShardError, ShardWorker};

    impl ShardWorker {
        pub(crate) fn refresh_act38side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
                if let Some(package) = package {
                    act38side::refresh(&mut player.player, package, now, None)?;
                }
                dtnext_rules::template_shop::refresh_firework_exchange(&mut player.player)?;
                Ok(())
            })
        }
    }

    activity_operation! {
        impl FireworkWorkshopCommand
        [OP_ACT38SIDE, "烟花装配工坊内容包不可用"] |player, package, uid, now, command| {
            let action = match &command {
                FireworkWorkshopCommand::ChangeAnimal(animal) => workshop::Action::ChangeAnimal(animal),
                FireworkWorkshopCommand::SaveSlots(slots) => workshop::Action::SaveSlots(slots),
            };
            workshop::apply(&mut player.player, package, now, action)?;
            let delta = player.take_delta_part();
            let body = match &command {
                FireworkWorkshopCommand::ChangeAnimal(animal) => {
                    let animal = serde_json::to_vec(animal)?;
                    response::firework_change_animal_body(&animal, delta.as_bytes())
                }
                FireworkWorkshopCommand::SaveSlots(_) => {
                    response::firework_save_plate_slots_body(delta.as_bytes())
                }
            };
            Ok(body)
        }
    }
}

mod act44side {
    use super::Act44SideCommand;
    use dtnext_rules::act44side::{self, Action};

    use crate::response;

    activity_operation! {
        Act44Side { activity_id: String, command: Act44SideCommand }
        [OP_ACT44SIDE, "相谈室·御影活动内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let (action, encode): (Action, fn(&[u8]) -> Vec<u8>) = match command {
                Act44SideCommand::StartGame => (Action::Start, response::act44side_start_game_body),
                Act44SideCommand::NextState { state } => {
                    (Action::Next(state), response::act44side_next_state_body)
                }
                Act44SideCommand::SelectChoice { index } => (
                    Action::Select(index),
                    response::act44side_select_choice_body,
                ),
                Act44SideCommand::UseInsight => (Action::Insight, response::act44side_use_insight_body),
            };
            let version = player.player.version();
            act44side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = if version == player.player.version() {
                player.take_delta_part_with_forced(&[&["activity", "TYPE_ACT44SIDE", activity_id]])
            } else {
                player.take_delta_part()
            };
            Ok(encode(delta.as_bytes()))
        }
    }
}
