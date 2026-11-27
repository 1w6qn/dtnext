/// 集成战略命令参数。WAL 操作号与协议载荷说明保留在对应变体上。
pub enum Rlv2Command {
    Copper(dtnext_rules::rlv2::CopperCommand),
    NodeMission(dtnext_rules::rlv2::NodeMissionAction),
    ExpeditionChoice { choice: Option<String>, leave: bool },
    ConfirmExpeditionReturn,
    /// /rlv2/createGame（WAL op=214）。
    CreateGame {
        theme: String,
        mode: String,
        mode_grade: i64,
        predefined_id: Option<String>,
        activity_id: Option<String>,
    },
    /// /rlv2/chooseInitialRelic（WAL op=215）。
    ChooseInitialRelic { select: String },
    /// /rlv2/chooseInitialRecruitSet（WAL op=216）。
    ChooseInitialRecruitSet { select: String },
    /// /rlv2/giveUpGame（WAL op=217；无对局时不写 WAL）。
    GiveUpGame,
    /// /rlv2/finishEvent（WAL op=218；进入第 1 层，payload 空）。
    FinishEvent,
    /// /rlv2/confirmPredict（WAL op=219；确认预测，payload 空）。
    ConfirmPredict,
    /// /rlv2/useTotem（WAL op=361；载荷含密文板实例和手动选中的节点）。
    UseTotem {
        totem_index: Vec<String>,
        node_index: Vec<String>,
    },
    /// /rlv2/moveAndBattleStart（WAL op=220；原地开战记录 stageId/squad）。
    MoveAndBattleStart {
        to: serde_json::Value,
        stage_id: Option<String>,
        squad: serde_json::Value,
    },
    /// /rlv2/battleFinish（WAL op=221；payload 为解密后的权威战报结果）。
    BattleFinish { data: String, sky_snapshot: Option<String> },
    /// /rlv2/chooseBattleReward（WAL op=222；payload {index,sub}）。
    ChooseBattleReward { index: i64, sub: i64 },
    /// /rlv2/finishBattleReward（WAL op=223；payload 空）。
    FinishBattleReward,
    /// /rlv2/moveTo（WAL op=224；payload {to}）。
    MoveTo { to: serde_json::Value },
    /// /rlv2/selectChoice（WAL op=225；payload {choice}）。
    SelectChoice { choice: String },
    /// /rlv2/activeRecruitTicket（WAL op=226；payload {id}）。
    ActiveRecruitTicket { id: String },
    /// /rlv2/recruitChar（WAL op=227；payload {ticketIndex,optionId}）。
    RecruitChar {
        ticket_index: String,
        option_id: String,
    },
    /// /rlv2/closeRecruitTicket（WAL op=228；payload {id}）。
    CloseRecruitTicket { id: String },
    /// /rlv2/getTicketAssistList（WAL op=284；payload 含已筛选的社交候选快照）。
    GetTicketAssistList {
        ticket_index: String,
        profession: String,
        assist_list: Vec<serde_json::Value>,
    },
    /// /rlv2/recruitAssistChar（WAL op=285；实际助战资料从票中已记录的列表读取）。
    RecruitAssistChar {
        ticket_index: String,
        profession: String,
        assist_uid: String,
        assist_char_id: String,
    },
    /// /rlv2/stashRecruitTicket（WAL op=286；payload {index}）。
    StashRecruitTicket { index: String },
    /// /rlv2/useStashedTicket（WAL op=287；payload {id}）。
    UseStashedTicket { id: String },
    /// /rlv2/diceChoice（WAL op=229；payload {choice}）。
    DiceChoice { choice: String },
    /// /rlv2/gameSettle（阶段 2；WAL op=230，payload 空）。
    /// 结算响应需强制下发 current 全量与 outer.<theme> 五节，故不同于普通 delta 端点。
    GameSettle,
    /// /rlv2/shopAction（WAL op=232；buyGoods/leaveShop 也适配到本请求）。
    ShopAction {
        buy: Vec<String>,
        recycle: Vec<String>,
        leave: bool,
    },
    /// /rlv2/refreshShop（WAL op=233）。
    RefreshShop,
    /// /rlv2/bankPut（WAL op=253）。
    BankPut,
    /// /rlv2/bankWithdraw（WAL op=254；旧版可带 count，2.7.91 空体）。
    BankWithdraw { count: Option<i64> },
    /// /rlv2/confirmTraderReturn（WAL op=255）。
    ConfirmTraderReturn,
    /// /rlv2/shopBattleStart（WAL op=256）。
    ShopBattleStart,
    /// /rlv2/readEndingChange（WAL op=257）。
    ReadEndingChange,
    /// /rlv2/setPinned（WAL op=258；id=None 表示取消置顶）。
    SetPinned { id: Option<String> },
    /// /rlv2/chooseInitialExploreTool（WAL op=259；payload {select}）。
    ChooseInitialExploreTool { select: String },
    /// /rlv2/confirmZoneReward（WAL op=260；payload {itemType}）。
    ConfirmZoneReward { item_type: String },
    /// /rlv2/rerollNode（WAL op=261；payload {nodeIndex}）。
    RerollNode { node_index: String },
    Sarkaz(Rlv2SarkazCommand),
    ScrapChangeVehicle { inst_id: Option<String> },
    ScrapDiscard { inst_id: String },
    ScrapIdentify { count: i64 },
    ScrapSacrificeChoice { choice: Option<String>, leave: bool },
    /// /rlv2/normal/unlockBuff（WAL op=297；载荷 {theme,buff}）。
    UnlockBuff { theme: String, buff: String },
    RefreshMonthMission { theme: String, index: i64 },
    ClaimSamples { theme: String, rewards: Vec<String> },
    PurchaseLevels { theme: String, reward: String, cost: i64 },
    /// /rlv2/specialZone/leave（WAL op=288；空载荷）。
    LeaveSpecialZone,
    /// /rlv2/gridZone/moveTo（WAL op=289；载荷 {route}）。
    GridZoneMoveTo { route: serde_json::Value },
    /// /rlv2/gridZone/moveAndBattleStart（WAL op=290；载荷 route/stageId/squad/battleId）。
    GridZoneMoveAndBattleStart {
        route: serde_json::Value,
        stage_id: String,
        squad: serde_json::Value,
    },
    /// /rlv2/gridZone/emptyStep（WAL op=291；空载荷）。
    GridZoneEmptyStep,
    /// /rlv2/gridZone/readStepZero（WAL op=292；空载荷）。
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
