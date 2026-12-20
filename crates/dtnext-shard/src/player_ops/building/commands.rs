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
