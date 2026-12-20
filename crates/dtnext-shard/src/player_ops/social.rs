use crate::persist;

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

player_operation! {
    SocialContext { phase_now: i64 }
    [Skip -> SocialProfileContext] |worker, uid, now| worker.social_context(uid, now, phase_now)
}

player_operation! {
    SocialCommand { action: String, args: serde_json::Value, take_delta: bool }
    [Skip -> SocialCommandResult] |worker, uid, now| worker.social_command(uid, now, &action, &args, take_delta)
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

player_operation! {
    /// 关系库的红点投递。只有接收者自己的游戏响应可以消费待发 delta。
    FriendRequestFlag { pending: bool, take_delta: bool }
    [Skip] |worker, uid, now| worker.friend_request_flag(uid, now, pending, take_delta)
}

player_operation! {
    /// 从已有账号读取留言板，访问好友时不能新建其存档。
    MessageBoardSnapshot {}
    [Skip] |worker, uid, now| worker.message_board_snapshot(uid, now)
}

player_operation! {
    VisitBuilding { friend_id: String }
    [Ordinary] |worker, uid, now| worker.visit_building(uid, now, &friend_id)
}

player_operation! {
    SetAssistCharList { assist_char_list: Vec<serde_json::Value> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_ASSIST_CHAR_LIST_V2, |player, _| {
            player.set_assist_char_list_response(&assist_char_list)
        })
}

player_operation! {
    SetCardShowMedal { boards: Vec<dtnext_rules::MedalBoardChoice> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_CARD_SHOW_MEDALS, |player, package| {
            player.set_card_show_medal_response(&boards, package)
        })
}

player_operation! {
    ReceiveSocialPoint {}
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_RECEIVE_SOCIAL_POINT_V2, |player, _| {
            player.receive_social_point_response()
        })
}
