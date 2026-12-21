use dtnext_rules::act9d0;

use crate::response;

activity_operation! {
    Act9D0ReadNews { activity_id: String, news_ids: Vec<String> }
    [OP_ACT9D0, "活动内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let news_ids = news_ids.as_slice();
        act9d0::read_news(&mut player.player, package, now, activity_id, news_ids)?;
        let delta = player.take_delta_part();
        Ok(response::type_act9d0_read_news_body(delta.as_bytes()))
    }
}
