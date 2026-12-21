use dtnext_rules::grant::RewardBundle;

/// 解码 RECYCLE 加速的 ItemBundle 列表；任一条目畸形时拒绝整批。
pub fn parse_recycle_cost_items(value: &serde_json::Value) -> Option<Vec<RewardBundle>> {
    value
        .as_array()?
        .iter()
        .map(|item| {
            Some(RewardBundle::new(
                item.get("id")?.as_str()?,
                item.get("count")?.as_i64()?,
                item.get("type")?.as_str()?,
            ))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClueOp {
    Daily,
    Send { clue_id: String, friend_id: String },
    /// 自动赠送只取库存中的第一张。
    SendAuto,
    Receive { clue_ids: Vec<String> },
    PutBoard { clue_id: String },
    PutBoardAuto,
    TakeBoard { ty: String },
    DeleteOwn { clue_id: String },
    DeleteReceive { clue_id: String },
    Box,
    MeetingReward,
    /// 读取时会推进 lastShowTs。
    BoardContent,
    ConfirmBoardReward,
    StartInfoShare,
    InfoShareReward { friend_count: i64 },
}
