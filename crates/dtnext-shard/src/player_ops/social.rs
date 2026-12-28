use crate::persist;
use dtnext_contract::response;
use std::sync::Arc;
pub use dtnext_rules::social_profile::SocialProfileContext;

pub struct SocialCommandResult {
    pub data: serde_json::Value,
    /// 已编码的 modified、deleted 字段，可直接交给契约响应编码器。
    pub delta: Vec<u8>,
}

pub struct SocialOutboxEntry {
    pub id: String,
    pub event: serde_json::Value,
}

player_operation! {
    SocialOutbox {}
    [Skip -> Vec<SocialOutboxEntry>] |worker, uid, _now| worker.social_outbox(uid)
}

player_operation! { |uid, now|
    SocialContext { phase_now: i64 } [Skip -> SocialProfileContext] => social_context(phase_now);
    SocialCommand { action: String, args: serde_json::Value, take_delta: bool } [Skip -> SocialCommandResult] =>
        social_command(&action, &args, take_delta);
}

player_operation! {
    SocialProfile {
        context: Option<Arc<SocialProfileContext>>,
        sort_keys: Arc<[String]>,
        nickname: Option<Arc<(String, String)>>,
    }
    [Skip] |worker, uid, _now|
        worker.social_profile(uid, context.as_deref(), &sort_keys, None, nickname.as_deref())
}

player_operation! {
    SocialNameCard {}
    [Skip] |worker, uid, now| worker.social_profile(uid, None, &[], Some(now), None)
}

player_operation! {
    SocialFriendLimit {}
    [Skip -> Option<usize>] |worker, uid, _now| worker.social_friend_limit(uid)
}

player_operation! {
    SocialFriendAccess {}
    [Skip -> Option<bool>] |worker, uid, _now| worker.social_friend_access(uid)
}

player_operation! { |uid, now|
    /// 关系库的红点投递。只有接收者自己的游戏响应可以消费待发 delta。
    FriendRequestFlag { pending: bool, take_delta: bool } [Skip] => friend_request_flag(pending, take_delta);
    /// 从已有账号读取留言板，访问好友时不能新建其存档。
    MessageBoardSnapshot {} [Skip] => message_board_snapshot();
    SetCardShowMedal { boards: Vec<dtnext_rules::MedalBoardChoice> } [Ordinary] =>
        request(persist::OP_SET_CARD_SHOW_MEDALS).commit_action(|player, package| {
            let previous = player.player.version();
            dtnext_rules::set_card_show_medals(&mut player.player, package, &boards)?;
            let view = (player.player.version() != previous)
                .then(|| player.own_medal_boards_wire_view())
                .flatten();
            let part = if let Some(mut view) = view {
                let part = view.take_delta_fields(&[]);
                player.player.clear_dirty();
                part
            } else {
                player.take_delta_part()
            };
            Ok(crate::ShardReply::plain(response::social_set_card_show_medal_body(part.as_bytes())))
        });
    ReceiveSocialPoint {} [Ordinary] =>
        request(persist::OP_RECEIVE_SOCIAL_POINT_V2).commit_action(|player, package| {
            if let Some(package) = package {
                // Expire the preceding day's excess before today's new grant.
                // Refreshing the separately stored reward is not a credit.
                dtnext_rules::credit_shop::settle_daily_carryover(&mut player.player, package, now)?;
                dtnext_rules::social_credit::refresh_daily(&mut player.player, package, now)?;
            }
            let outcome = dtnext_rules::receive_social_point(&mut player.player, package)?;
            operation_info!("player::account", point = outcome.point, "receiveSocialPoint");
            player.social_point_reply(outcome.point, response::social_receive_social_point_body)
        });
}

player_rules! { |now, player|
    SetAssistCharList { assist_char_list: Vec<serde_json::Value> } [commit_action OP_SET_ASSIST_CHAR_LIST_V2]
        |_| outcome = dtnext_rules::set_assist_char_list(player.package.as_deref(), &assist_char_list)
        log("player::account", count = outcome.count, "setAssistCharList") => social_set_assist_char_list_body;
}
