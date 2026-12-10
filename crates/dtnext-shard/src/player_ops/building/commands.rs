//! 基建同步、制造、贸易与回收站的请求参数。

use dtnext_rules::grant::RewardBundle;

pub enum BuildingCommand {
    Sync {
        accept_gzip: bool,
    },
    SettleManufacture {
        room_slot_ids: Vec<String>,
        supplement: i64,
    },
    ChangeManufactureSolution {
        room_slot_id: String,
        target_formula_id: String,
        solution_count: i64,
    },
    AccelerateSolution {
        slot_id: String,
        cost: Option<i64>,
    },
    SettleRecycleRoom {
        room_slot_ids: Vec<String>,
    },
    BoostRecycleRoom {
        room_slot_id: String,
        costs: Vec<RewardBundle>,
    },
    SettleSale {
        room_slot_ids: Vec<String>,
    },
    DeliveryOrder {
        slot_id: String,
        order_id: Option<i64>,
    },
    DeliveryBatchOrder {
        slot_list: Vec<String>,
    },
    AccelerateOrder {
        slot_id: String,
        order_id: Option<i64>,
        cost: Option<i64>,
    },
    ChangeStrategy {
        slot_id: String,
        strategy: String,
    },
    ChangeSaleSolution {
        slot_id: String,
        strategy: Option<String>,
        stock_limit: Option<i64>,
    },
    DeleteOrder {
        slot_id: String,
        order_id: i64,
    },
}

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
    /// getDailyClue：领取当日线索。
    Daily,
    /// sendClue：把指定线索送给好友。
    Send { clue_id: String, friend_id: String },
    /// sendClueAuto：自动送出库存里的第一张线索。
    SendAuto,
    /// receiveClueToStock：把好友线索收进自有库存。
    Receive { clue_ids: Vec<String> },
    /// putClueToTheBoard：把线索放上留言板。
    PutBoard { clue_id: String },
    /// putClueToTheBoardAuto：自动上板全部可上线索。
    PutBoardAuto,
    /// takeClueFromBoard：按阵营从留言板取回线索。
    TakeBoard { ty: String },
    /// deleteOwnClue：回收自有线索。
    DeleteOwn { clue_id: String },
    /// deleteReceiveClue：删除接收到的线索。
    DeleteReceive { clue_id: String },
    /// getClueBox：查看线索盒（先清理过期线索）。
    Box,
    /// getMeetingroomReward：领取会客室信用点奖励。
    MeetingReward,
    /// getMessageBoardContent：读取留言板内容并推进 lastShowTs。
    BoardContent,
    /// confirmMessageBoardReward：领取上周留言板社交点。
    ConfirmBoardReward,
    /// startInfoShare：推进情报分享会话 + 会客室干员 AP 累积。
    StartInfoShare,
    /// getInfoShareReward：推进会话 + 按好友访客数累积主动信用（socialReward.search）。
    InfoShareReward { friend_count: i64 },
}

impl ClueOp {
    pub(crate) fn to_payload(&self) -> serde_json::Value {
        match self {
            Self::Daily => serde_json::json!({ "op": "daily" }),
            Self::Send { clue_id, friend_id } => serde_json::json!({
                "op": "send",
                "clueId": clue_id,
                "friendId": friend_id,
            }),
            Self::SendAuto => serde_json::json!({ "op": "sendAuto" }),
            Self::Receive { clue_ids } => serde_json::json!({
                "op": "receive",
                "clueIds": clue_ids,
            }),
            Self::PutBoard { clue_id } => serde_json::json!({
                "op": "putBoard",
                "clueId": clue_id,
            }),
            Self::PutBoardAuto => serde_json::json!({ "op": "putBoardAuto" }),
            Self::TakeBoard { ty } => serde_json::json!({ "op": "takeBoard", "ty": ty }),
            Self::DeleteOwn { clue_id } => serde_json::json!({
                "op": "deleteOwn",
                "clueId": clue_id,
            }),
            Self::DeleteReceive { clue_id } => serde_json::json!({
                "op": "deleteReceive",
                "clueId": clue_id,
            }),
            Self::Box => serde_json::json!({ "op": "box" }),
            Self::MeetingReward => serde_json::json!({ "op": "meetingReward" }),
            Self::BoardContent => serde_json::json!({ "op": "messageBoardContent" }),
            Self::ConfirmBoardReward => serde_json::json!({ "op": "confirmBoardReward" }),
            Self::StartInfoShare => serde_json::json!({ "op": "startInfoShare" }),
            Self::InfoShareReward { friend_count } => serde_json::json!({
                "op": "infoShareReward",
                "friendCount": friend_count,
            }),
        }
    }
}
