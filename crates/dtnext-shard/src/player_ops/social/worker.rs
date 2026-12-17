use crate::*;

impl ShardWorker {
    pub(crate) fn set_assist_char_list(
        &mut self,
        uid: &str,
        now: i64,
        assist_char_list: &[serde_json::Value],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_SET_ASSIST_CHAR_LIST_V2, |player, _| {
            player.set_assist_char_list_response(assist_char_list)
        })
    }

    /// 冻结实际社交分区，重放不按新内容包重新校验已提交选择。
    pub(super) fn set_card_show_medal(
        &mut self,
        uid: &str,
        now: i64,
        boards: &[dtnext_rules::MedalBoardChoice],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_SET_CARD_SHOW_MEDALS, |player, package| {
            player.set_card_show_medal_response(boards, package)
        })
    }

    pub(crate) fn receive_social_point(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_RECEIVE_SOCIAL_POINT_V2, |player, _| {
            player.receive_social_point_response()
        })
    }
}
