mod social;

use super::Act20SideCommand;
use crate::activities::response_field;
use crate::{persist, response};
use dtnext_rules::act20side;

player_operation! {
    impl Act20SideCommand [Ordinary]
    |worker, uid, now, mut_command| {
        let mut command = mut_command;
        if worker.store.is_none() {
            if let Act20SideCommand::Judge { candidates, .. } = &mut command {
                candidates.clear();
            }
        }
        worker.request(uid, now, persist::OP_ACT20SIDE).commit_package("理想城内容包不可用", |player, package| {
            let (field, encode): (_, fn(&[u8], &[u8]) -> Vec<u8>) = match &command {
                Act20SideCommand::Judge { .. } => ("versus", response::exhibition_judge_body),
                Act20SideCommand::Pick { .. } => ("items", response::exhibition_pick_body),
            };
            let out = act20side::execute(
                &mut player.player,
                package,
                now,
                command,
                rand::random(),
                uid,
            )?;
            Ok(encode(&response_field(&out, "理想城", field)?, player.take_delta_part().as_bytes()))
        })
    }
}
