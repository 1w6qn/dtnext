use dtnext_rules::act36side;

use crate::response;

activity_operation! {
    Act36SideClaim { activity_id: String }
    [OP_ACT36SIDE, "泰拉饭内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let reward = act36side::claim(&mut player.player, package, now, activity_id)?;
        let reward = serde_json::to_vec(&reward)?;
        let delta = player.take_delta_part();
        Ok(response::act36side_confirm_dex_nav_reward_body(
            &reward,
            delta.as_bytes(),
        ))
    }
}
