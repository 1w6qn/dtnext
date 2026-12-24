use dtnext_rules::act27side::{self, Action};

use crate::response;

activity_operation! {
    Act27Side { activity_id: String, command: Action }
    [OP_ACT27SIDE, "火山旅梦内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let encode: Option<fn(&[u8]) -> Vec<u8>> = match command {
            Action::NextDay => Some(response::act27side_next_day_body),
            Action::Start => Some(response::act27side_sale_start_body),
            Action::InquirePurchase { .. } => Some(response::act27side_inquire_purchase_body),
            Action::Purchase { .. } => Some(response::act27side_purchase_body),
            Action::InquireSell => Some(response::act27side_inquire_sell_body),
            Action::Sell { .. } => Some(response::act27side_sell_body),
            Action::Settle => None,
        };
        let settlement =
            act27side::apply(&mut player.player, package, now, activity_id, command)?;
        let delta = player.take_delta_part();
        let body = if let Some(settlement) = settlement {
            let rewards = serde_json::to_vec(&settlement.rewards)?;
            response::act27side_sale_settle_body(
                settlement.point_prev,
                &rewards,
                delta.as_bytes(),
            )
        } else {
            encode.expect("营业结算必须返回奖励回执")(delta.as_bytes())
        };
        Ok(body)
    }
}
