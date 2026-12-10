pub use dtnext_rules::rlv2::NodeMissionAction;

/// 集成战略命令参数。
pub enum Rlv2Command {
    Copper(dtnext_rules::rlv2::CopperCommand),
    NodeMission(NodeMissionAction),
    ExpeditionChoice { choice: Option<String>, leave: bool },
    ConfirmExpeditionReturn,
    CreateGame {
        theme: String,
        mode: String,
        mode_grade: i64,
        predefined_id: Option<String>,
        activity_id: Option<String>,
    },
    ChooseInitialRelic { select: String },
    ChooseInitialRecruitSet { select: String },
    /// 无对局时可以直接放弃。
    GiveUpGame,
    FinishEvent,
    ConfirmPredict,
    UseTotem {
        totem_index: Vec<String>,
        node_index: Vec<String>,
    },
    MoveAndBattleStart {
        to: serde_json::Value,
        stage_id: Option<String>,
        squad: serde_json::Value,
    },
    BattleFinish { data: String, sky_snapshot: Option<String> },
    ChooseBattleReward { index: i64, sub: i64 },
    FinishBattleReward,
    MoveTo { to: serde_json::Value },
    SelectChoice { choice: String },
    ActiveRecruitTicket { id: String },
    RecruitChar {
        ticket_index: String,
        option_id: String,
    },
    CloseRecruitTicket { id: String },
    /// 将本次查到的候选保存到招募券。
    GetTicketAssistList {
        ticket_index: String,
        profession: String,
        assist_list: Vec<serde_json::Value>,
    },
    /// 从招募券保存的候选资料中招募。
    RecruitAssistChar {
        ticket_index: String,
        profession: String,
        assist_uid: String,
        assist_char_id: String,
    },
    StashRecruitTicket { index: String },
    UseStashedTicket { id: String },
    DiceChoice { choice: String },
    /// 结算响应需要下发完整的 current 以及 outer 中当前主题的五个分区。
    GameSettle,
    /// 购买和离店请求共用本操作。
    ShopAction {
        buy: Vec<String>,
        recycle: Vec<String>,
        leave: bool,
    },
    RefreshShop,
    BankPut,
    /// 旧客户端可带 count，2.7.91 发送空对象。
    BankWithdraw { count: Option<i64> },
    ConfirmTraderReturn,
    ShopBattleStart,
    ReadEndingChange,
    /// id 为空时取消置顶。
    SetPinned { id: Option<String> },
    ChooseInitialExploreTool { select: String },
    ConfirmZoneReward { item_type: String },
    RerollNode { node_index: String },
    Sarkaz(Rlv2SarkazCommand),
    ScrapChangeVehicle { inst_id: Option<String> },
    ScrapDiscard { inst_id: String },
    ScrapIdentify { count: i64 },
    ScrapSacrificeChoice { choice: Option<String>, leave: bool },
    UnlockBuff { theme: String, buff: String },
    RefreshMonthMission { theme: String, index: i64 },
    ClaimSamples { theme: String, rewards: Vec<String> },
    PurchaseLevels { theme: String, reward: String, cost: i64 },
    LeaveSpecialZone,
    GridZoneMoveTo { route: serde_json::Value },
    GridZoneMoveAndBattleStart {
        route: serde_json::Value,
        stage_id: String,
        squad: serde_json::Value,
    },
    GridZoneEmptyStep,
    GridZoneReadStepZero,
}

/// 萨卡兹的无终奇语局内命令。
pub enum Rlv2SarkazCommand {
    LoseFragment {
        fragment_index: String,
    },
    UseInspiration {
        fragment_index: String,
    },
    SetTroopCarry {
        troop_carry: Vec<String>,
    },
    Alchemy {
        leave: bool,
        fragment_index: Vec<String>,
    },
    AlchemyReward {
        index: i64,
    },
    UpgradeNode {
        node_type: String,
    },
}
