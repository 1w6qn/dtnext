//! 玩家请求与 WAL 线索操作的分片内命令契约。
//!
//! 该模块定义网络层可构造的命令形状；请求处理和状态提交仍由分片运行时负责。

use super::*;
pub use dtnext_rules::act12side::Action as Act12SideCommand;
use dtnext_rules::grant::RewardBundle;
use dtnext_rules::vec_break::Version as VecBreakVersion;

mod rlv2;
pub use rlv2::{Rlv2Command, Rlv2SarkazCommand};

pub struct NativeQuestAssist {
    pub request_key: String,
    pub stale: bool,
}

pub enum TeamQuestCommand {
    Refresh,
    Confirm { mission_ids: Vec<String> },
    Claim { milestone_id: Option<String> },
    Join { team_id: String },
    Leave { operate: i64 },
    RefreshInvites,
    SendInvite { to_uid: String, is_friend: bool },
    ProcessInvite { from_uid: String, from_idx: i64, operate: i64, can_accept: bool },
    SwitchInvite { operate: i64 },
}

pub enum Act24SideCommand {
    Eat { meal: String },
    SetTool { tools: Vec<String> },
    Alchemy { gacha_box: String, items: std::collections::BTreeMap<String, i32> },
    GetHuntCollectRewards,
    BattleStart {
        stage_id: String,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
    },
    BattleFinish {
        data: Option<String>,
        battle_data: Option<serde_json::Value>,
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

/// 邮件附件入账条目（reactor → shard；与 rules::RewardBundle 同形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailGrantItem {
    pub id: String,
    pub count: i64,
    pub item_type: String,
}

pub enum ActivityMissionClaim {
    Single(String),
    List(Vec<String>),
    Group(String),
}

pub enum Act5D1Action {
    GetInfo {
        activity_id: String,
        keys: Vec<String>,
    },
    GetGoodsList {
        activity_id: String,
    },
    BuyRune {
        activity_id: String,
        stage_id: String,
        rune_id: String,
    },
    BuyGoods {
        activity_id: String,
        good_id: String,
        count: i64,
    },
}

pub enum MainlineBpClaim {
    Milestone(String),
    All(i64),
    Infinite(i64),
}

pub enum Act35SideCommand {
    Create { challenge_id: String },
    ToBuy,
    RefreshShop,
    BuyCard { slot: i64 },
    BuySlot,
    ToProcess,
    Process { cards: Vec<String> },
    NextRound,
    Settle,
}

pub enum Act38SideCommand {
    GetInfo,
    CompletePuzzle {
        puzzle_id: String,
        solution: Vec<FireworkPlateSlot>,
    },
    UseHint {
        puzzle_id: String,
        solution: Vec<FireworkPlateSlot>,
    },
}

pub enum FireworkWorkshopCommand {
    ChangeAnimal(String),
    SaveSlots(Vec<FireworkPlateSlot>),
}

pub enum Act42SideCommand {
    GetDailyRewards,
    GetDailyTrustedItem,
    AcceptTask { task_id: String },
    ConfirmTask { task_id: String },
}

pub enum Act44SideCommand {
    StartGame,
    NextState { state: i64 },
    SelectChoice { index: i64 },
    UseInsight,
}

pub enum Act54SideCommand {
    Reading { spread_id: String },
    GetFinalReward,
}

pub enum Act46SideCommand {
    StartGame {
        activity_id: String,
        stage_id: String,
    },
    Move {
        activity_id: String,
        index: i32,
    },
    Mining {
        activity_id: String,
        index: i32,
    },
    EndRound {
        activity_id: String,
    },
    SettleGame {
        activity_id: String,
    },
}

pub enum Act29SideCommand {
    StartMajorInvest,
    Synthesise {
        fragments: Vec<String>,
        orche_id: Option<String>,
    },
    CommitMelody {
        melody_id: String,
        npc: String,
    },
}

pub enum Act3D0Command {
    SelectFaction { faction: String },
    ClaimMilestone { reward_id: String },
    Draw { pool_id: String, count: i64 },
}

pub enum StoryCollectionLegacyCommand {
    ClaimReward { reward_id: String },
    UnlockStory { reward_id: String },
    FinishStory { story_id: String },
}

pub enum ArcadeCommand {
    Start {
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: Option<String>,
    },
    Finish {
        activity_id: String,
        data: String,
        battle_data: serde_json::Value,
    },
    Claim {
        activity_id: String,
        milestone_id: Option<String>,
    },
}

pub enum BossRushCommand {
    Start {
        stage_id: String,
        team_id: String,
        own_slots: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
    SelectRelic { relic_id: String },
    UpgradeRelic { relic_id: String },
    ClaimMilestone { milestone_id: Option<String> },
}

pub enum Act42D0Command {
    Start {
        stage_id: String,
        challenge: bool,
        buffs: Vec<String>,
        squad: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        challenge: bool,
        data: String,
        battle_data: serde_json::Value,
    },
    Claim {
        milestones: Vec<String>,
    },
}

pub enum ActDpCommand {
    Start {
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
        one_click_activation: serde_json::Value,
        trap_status: serde_json::Value,
    },
}

pub enum FootballCommand {
    Start {
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: Option<String>,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
    ClaimMilestone {
        milestone_id: Option<String>,
    },
}

pub enum InterlockCommand {
    Claim { milestone_id: Option<String> },
    RefreshSquad { stage_id: String },
    SetSquad { stage_id: String, squad: serde_json::Value },
    SetDefend { stage_id: String, is_defend: bool },
    Start {
        stage_id: String,
        use_special: bool,
        practice: bool,
        replay: bool,
        final_trial: bool,
    },
    Finish {
        data: String,
        battle_data: Option<serde_json::Value>,
        final_trial: bool,
    },
}

pub enum ArkOdcCommand {
    BattleStart {
        group_id: String,
        topic_id: String,
        stage_id: String,
    },
    BattleFinish {
        data: String,
        battle_data: serde_json::Value,
        operation_id: String,
        actor_id: String,
    },
    SavePosition {
        group_id: String,
        topic_id: String,
        x: f64,
        y: f64,
        z: f64,
    },
    TriggerInteraction {
        group_id: String,
        topic_id: String,
        operation_id: String,
        actor_id: String,
        avg_id: Option<String>,
        award_id: Option<String>,
    },
    Restart {
        group_id: String,
        topic_id: String,
    },
}

/// 分片命令（M1：账号同步类 + 模块 #1 + 关停）。
pub enum ShardRequest {
    SyncData {
        uid: String,
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncStatus {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncPushMessage {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：基建同步（时间线 tick + 完整 building + 独立字节缓存）。
    BuildingSync {
        uid: String,
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：制造站结算（产出换物品、扣材料/金币、免费配方补货）。
    SettleManufacture {
        uid: String,
        now: i64,
        room_slot_ids: Vec<String>,
        supplement: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SettleRecycleRoom {
        uid: String,
        now: i64,
        room_slot_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    BoostRecycleRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        costs: Vec<RewardBundle>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：房间交互（干员派驻/换班；WAL op=5）。
    AssignChar {
        uid: String,
        now: i64,
        room_slot_id: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量换班（空体 = 全局自动预设队列轮换；WAL op=6）。
    BatchChangeWorkChar {
        uid: String,
        now: i64,
        room_slot_id: Option<String>,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量休息（显式清岗 + 自动把心情耗尽的干员补进宿舍；WAL op=12）。
    BatchRestChar {
        uid: String,
        now: i64,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：应用指定预设；旧请求不带 index 时自动推荐（WAL op=13）。
    UseOnePresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：追加一个预设队列（用当前排班或显式列表；WAL op=14）。
    AddPresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：删除指定下标的预设队列（WAL op=15）。
    DeletePresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：覆盖指定下标的预设队列（WAL op=16）。
    EditPresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        queue: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：更换制造方案（先结算已产出再切配方；WAL op=7）。
    ChangeManufactureSolution {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_formula_id: String,
        solution_count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：建造房间（成本/解锁/电力校验 + 建造计时；WAL op=8）。
    BuildRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        room_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：升级房间（解锁/成本/电力校验 + 目标等级钳制；WAL op=9）。
    UpgradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：完成建造/升级（state=1 且计时已到 → state=2；WAL op=10）。
    CompleteUpgradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：降级房间（CanLevelDown/电力校验；WAL op=11）。
    DegradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        reply: oneshot::Sender<ShardResult>,
        target_level: Option<i64>,
    },
    /// 模块 #2：切换基建背景音乐（只写 building.music；WAL op=17）。
    ChangeBgm {
        uid: String,
        now: i64,
        music_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：设置基建助战干员（同一干员只占一个位；WAL op=18）。
    SetBuildingAssist {
        uid: String,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：购买基建无人机（理智/源石兑换，封顶 maxValue；WAL op=20）。
    BuyLabor {
        uid: String,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：设置私人宿舍归属（旧 owner 迁出、新 owner 唯一；WAL op=21）。
    SetPrivateDormOwner {
        uid: String,
        now: i64,
        slot_id: String,
        char_inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：清空房间槽位（charInstIds 全置 -1；WAL op=22）。
    CleanRoomSlot {
        uid: String,
        now: i64,
        room_slot_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #1：使用物品（真实变更 → delta → 缓存失效全链路）。
    UseItem {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：加工站合成（配方解锁 + 成本修正 + 确定性消耗；WAL op=19）。
    WorkshopSynthesis {
        uid: String,
        now: i64,
        formula_id: String,
        times: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：贸易站结算（结算每个房间的全部库存订单；WAL op=23）。
    SettleSale {
        uid: String,
        now: i64,
        room_slot_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：交付单笔贸易订单（按 instId，缺省队首；WAL op=24）。
    DeliveryOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量交付贸易订单（每个房间全部库存；WAL op=25）。
    DeliveryBatchOrder {
        uid: String,
        now: i64,
        slot_list: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：无人机加速贸易订单（消耗 labor 后立即结算；WAL op=26）。
    AccelerateOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: Option<i64>,
        cost: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：会客室/线索（11 个端点共用；WAL op=27，payload 带 op + 参数）。
    Clue {
        uid: String,
        now: i64,
        op: ClueOp,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #2：/building/gainIntimacy（单名干员加信赖；WAL op=28）。
    GainIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/gainAllIntimacy（在岗 + 助战；WAL op=29）。
    GainAllIntimacy {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/gainAssistIntimacy（领取指定干员助战信赖；WAL op=30）。
    GainAssistIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/confirmPrivateDormIntimacy（抬到上限；WAL op=31）。
    ConfirmPrivateDormIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/getAssistReport（只读，200，不写 WAL）。
    GetAssistReport {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/getThumbnailUrl（只读，200，不写 WAL）。
    GetThumbnailUrl {
        uid: String,
        solution_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/upgradeDiyLevel（刷 event.building；WAL op=32）。
    UpgradeDiyLevel {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeStrategy（WAL op=33）。
    ChangeStrategy {
        uid: String,
        now: i64,
        slot_id: String,
        strategy: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeSaleSolution（WAL op=34）。
    ChangeSaleSolution {
        uid: String,
        now: i64,
        slot_id: String,
        strategy: Option<String>,
        stock_limit: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/deleteOrder（WAL op=35）。
    DeleteOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/workshopDecomposition（家具分解；WAL op=36）。
    WorkshopDecomposition {
        uid: String,
        now: i64,
        furni_id: String,
        times: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changePresetName（预设队列名称；WAL op=37）。
    ChangePresetName {
        uid: String,
        now: i64,
        slot_id: Option<String>,
        name: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/saveDiyPresetSolution（WAL op=38）。
    SaveDiyPresetSolution {
        uid: String,
        now: i64,
        payload: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeDiySolution（WAL op=39）。
    ChangeDiySolution {
        uid: String,
        now: i64,
        room_slot_id: String,
        solution: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/editLockQueue（WAL op=40）。
    EditLockQueue {
        uid: String,
        now: i64,
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/accelerateSolution（WAL op=41）。
    AccelerateSolution {
        uid: String,
        now: i64,
        slot_id: String,
        cost: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/upgradeSpecialization（WAL op=42）。
    UpgradeSpecialization {
        uid: String,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/completeUpgradeSpecialization（WAL op=43）。
    CompleteUpgradeSpecialization {
        uid: String,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：列出驻留、WAL 与状态库中真实存在的账号，不物化新玩家。
    SocialPlayerIds { reply: oneshot::Sender<ShardResult> },
    BuildingVisitSnapshot {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    SocialRead {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SocialCommand {
        uid: String,
        now: i64,
        action: String,
        args: serde_json::Value,
        take_delta: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：读好友资料；详情模式只接受已有账号并恢复其持久化状态。
    SocialProfile {
        uid: String,
        /// 名片详情只接受已有账号，并从持久化状态恢复非驻留账号。
        require_existing: bool,
        context: Option<dtnext_rules::social_profile::SocialProfileContext>,
        sort_keys: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    SocialFriendLimit {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：写 pushFlags 的某个键（好友申请红点；WAL op=44）。
    ///
    /// 响应 bytes 是 delta 的**内层片段**（"modified":...,"deleted":...），
    /// 供 reactor 用契约编码器重新拼社交响应。
    SetPushFlag {
        uid: String,
        now: i64,
        key: String,
        value: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 会客室：读一个账号的留言板内容（只读；玩家不在内存时用种子存档拼）。
    MessageBoardSnapshot {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 会客室：访问好友基建（访客信用每日计次；WAL op=45）。
    VisitBuilding {
        uid: String,
        now: i64,
        friend_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：设置助战干员列表（WAL op=46）。
    SetAssistCharList {
        uid: String,
        now: i64,
        assist_char_list: Vec<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：原子设置名片勋章展示列表。
    SetCardShowMedal {
        uid: String,
        now: i64,
        boards: Vec<dtnext_rules::MedalBoardChoice>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：领取昨日社交信用（WAL op=48）。
    ReceiveSocialPoint {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeSecretary（WAL op=49）。
    ChangeSecretary {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skin_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeAvatar（WAL op=50）。
    ChangeAvatar {
        uid: String,
        now: i64,
        avatar_type: String,
        avatar_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeResume（WAL op=51）。
    ChangeResume {
        uid: String,
        now: i64,
        resume: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/bindNickName（WAL op=52）。
    BindNickName {
        uid: String,
        now: i64,
        nick_name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/useRenameCard（WAL op=53）。
    UseRenameCard {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<i64>,
        nick_name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/buyAp（WAL op=54）。
    BuyAp {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/exchangeDiamondShard（WAL op=55）。
    ExchangeDiamondShard {
        uid: String,
        now: i64,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/useItems（WAL op=56）。
    UseItems {
        uid: String,
        now: i64,
        items: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    ConfirmActivityMission {
        uid: String,
        now: i64,
        activity_id: String,
        claim: ActivityMissionClaim,
        reply: oneshot::Sender<ShardResult>,
    },
    DefaultActivityShopInfo {
        uid: String,
        now: i64,
        activity_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    DefaultActivityExchangeShop {
        uid: String,
        now: i64,
        activity_id: String,
        good_id: String,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    ClaimCollectionRewards {
        uid: String,
        now: i64,
        activity_id: String,
        index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    MainlineBp {
        uid: String,
        now: i64,
        activity_id: String,
        claim: MainlineBpClaim,
        reply: oneshot::Sender<ShardResult>,
    },
    FifthAnniv {
        uid: String,
        now: i64,
        path: String,
        body: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMission（WAL op=57）。
    ConfirmMission {
        uid: String,
        now: i64,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMissionList（WAL op=58）。
    ConfirmMissionList {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/autoConfirmMissions（WAL op=59）。
    AutoConfirmMissions {
        uid: String,
        now: i64,
        mission_type: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMissionGroup（WAL op=60）。
    ConfirmMissionGroup {
        uid: String,
        now: i64,
        mission_group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMultiGroupMissionList（WAL op=61）。
    /// 官服客户端实际传 `missionIds`（抓包 R-1786877191677-0085），旧实现只读
    /// `missionGroupIds` 会让批量领取空转；两个字段都收，分别按任务/任务组处理。
    ConfirmMultiGroupMissionList {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        mission_group_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/exchangeMissionRewards（WAL op=62）。
    ExchangeMissionRewards {
        uid: String,
        now: i64,
        target_rewards_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/setDefaultSkill（WAL op=63）。
    SetDefaultSkill {
        uid: String,
        now: i64,
        char_inst_id: i64,
        default_skill_index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/upgradeSkill（WAL op=64）。
    UpgradeSkill {
        uid: String,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeCharSkin（WAL op=65）。
    ChangeCharSkin {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skin_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeCharTemplate（WAL op=66）。
    ChangeCharTemplate {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeSkinSpState（WAL op=67）。
    ChangeSkinSpState {
        uid: String,
        now: i64,
        skin_id: String,
        is_special: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/boostPotential（WAL op=68）。
    BoostPotential {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        target_rank: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/setCharVoiceLan（WAL op=69）。
    SetCharVoiceLan {
        uid: String,
        now: i64,
        char_list: Vec<i64>,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/batchSetCharVoiceLan（WAL op=70）。
    BatchSetCharVoiceLan {
        uid: String,
        now: i64,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/char/changeMarkStar（WAL op=71）。
    ChangeMarkStar {
        uid: String,
        now: i64,
        marks: serde_json::Map<String, serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/lockChar（校验空操作，不写 WAL）。
    LockChar {
        uid: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/sellChar（校验空操作，不写 WAL）。
    SellChar {
        uid: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeChar（WAL op=72）。
    UpgradeChar {
        uid: String,
        now: i64,
        char_inst_id: i64,
        exp_mats: Vec<(String, i64)>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/evolveChar（WAL op=73）。
    EvolveChar {
        uid: String,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/evolveCharUseItem（WAL op=74）。
    EvolveCharUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem（WAL op=75）。
    UpgradeCharLevelMaxUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem（WAL op=76）。
    UpgradeSpecializedSkillUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/setEquipment（WAL op=77）。
    SetEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/unlockEquipment（WAL op=78）。
    UnlockEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeEquipment（WAL op=79）。
    UpgradeEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/homeTheme/change（WAL op=80）。
    SetHomeTheme {
        uid: String,
        now: i64,
        theme_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/background/setBackground（WAL op=81）。
    SetBackground {
        uid: String,
        now: i64,
        bg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    BindBirthday {
        uid: String,
        now: i64,
        month: i64,
        day: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    ConfirmShareMission {
        uid: String,
        now: i64,
        share_mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    SetFriendPrivate {
        uid: String,
        now: i64,
        enabled: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/setting/perf/setLowPower（WAL op=82）。
    SetLowPower {
        uid: String,
        now: i64,
        new_value: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/npcAudio/changeLan（WAL op=83）。
    NpcAudioChangeLan {
        uid: String,
        now: i64,
        char_id: String,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/setCurrent（WAL op=84）。
    CharRotationSetPresetRandom {
        uid: String,
        now: i64,
        enabled: bool,
        preset_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    CharRotationSetCurrent {
        uid: String,
        now: i64,
        preset_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/createPreset（WAL op=85）。
    CharRotationCreatePreset {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/deletePreset（WAL op=86）。
    CharRotationDeletePreset {
        uid: String,
        now: i64,
        preset_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/updatePreset（WAL op=87）。
    CharRotationUpdatePreset {
        uid: String,
        now: i64,
        preset_id: String,
        flag: i64,
        data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：邮件附件发放（WAL op=88）；items 为待入账的邮件附件（type/id/count）。
    MailGrantItems {
        uid: String,
        now: i64,
        items: Vec<MailGrantItem>,
        /// true = receiveAllMail（响应无 result 字段），false = receiveMail。
        all: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/getMetaInfoList（读状态库 aux 行）。
    MailMeta {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/listMailBox。
    MailList {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/receiveMail（标记 + 入账同一命令内完成）。
    MailReceive {
        uid: String,
        now: i64,
        mail_id: i64,
        mail_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/receiveAllMail。
    MailReceiveAll {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/removeAllReceivedMail。
    MailRemoveAll {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/squadFormation（WAL op=89）。
    SquadFormation {
        uid: String,
        now: i64,
        squad_id: i64,
        slots: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/changeSquadName（WAL op=90）。
    ChangeSquadName {
        uid: String,
        now: i64,
        squad_id: i64,
        name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /quest/unlockStageFog。
    UnlockStageFog {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/unlockHideStage（WAL op=91）。
    UnlockHideStage {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/editStageSixStarTag（六星词条保存，WAL op=275）。
    EditStageSixStarTag {
        uid: String,
        now: i64,
        stage_id: String,
        selected: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/confirmSixStarReward（六星里程碑领奖，WAL op=276）。
    ConfirmSixStarReward {
        uid: String,
        now: i64,
        group_id: String,
        reward_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/finishStoryStage（WAL op=92）。
    FinishStoryStage {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getMainlineCache（WAL op=93）。
    GetMainlineCache {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getCowLevelReward（WAL op=94）。
    GetCowLevelReward {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getMainlineRecordRewards（WAL op=95）。
    GetMainlineRecordRewards {
        uid: String,
        now: i64,
        stage_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    QuestAssistContext {
        uid: String,
        squad_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getAssistList 的职业查询（只读；按 charId 回职业名）。
    QuestCharProfessions {
        char_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #9：/reslock/*（WAL op=96；payload 的 op 区分四条方向）。
    Reslock {
        uid: String,
        now: i64,
        kind: dtnext_rules::ReslockKind,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/medal/rewardMedal（WAL op=97）。
    MedalReward {
        uid: String,
        now: i64,
        medal_id: String,
        group: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/medal/setCustomData（WAL op=98）。
    MedalSetCustomData {
        uid: String,
        index: Option<String>,
        data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/businessCard/editNameCard（WAL op=99）。
    EditNameCard {
        uid: String,
        now: i64,
        flag: i64,
        content: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/checkIn（WAL op=100）。
    CheckIn {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/recvLongTermCheckInReward（WAL op=274）。
    UserRecvLongTermCheckInReward {
        uid: String,
        now: i64,
        group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/getCgCollection（服务器侧收藏列表，无状态变更）。
    CgGetCollection {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/addCgCollection（WAL op=277）。
    CgAddCollection {
        uid: String,
        now: i64,
        cg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/removeCgCollection（WAL op=277，与添加共用）。
    CgRemoveCollection {
        uid: String,
        now: i64,
        cg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/unlockClue（WAL op=278）。
    MainlineClueUnlock {
        uid: String,
        now: i64,
        clue_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/readClue（WAL op=278）。
    MainlineClueRead {
        uid: String,
        now: i64,
        clue_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/getRewards（WAL op=278）。
    MainlineClueRewards {
        uid: String,
        now: i64,
        ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    UnlockSpecialOperatorNode {
        uid: String,
        now: i64,
        inst_id: String,
        node_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /troop/pinSpecialOperator（WAL op=279）。
    PinSpecialOperator {
        uid: String,
        now: i64,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/receiveTeamCollectionReward（WAL op=101）。
    TeamCollectionReward {
        uid: String,
        now: i64,
        reward_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/markStoryAcceKnown（WAL op=102）。
    StoryReviewMarkAcceKnown {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/readStory（WAL op=103）。
    StoryReviewRead {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/unlockStoryByCoin（WAL op=104）。
    StoryReviewUnlock {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/rewardGroup（WAL op=105）。
    StoryReviewRewardGroup {
        uid: String,
        now: i64,
        group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/trailReward（WAL op=106）。
    StoryReviewTrailReward {
        uid: String,
        now: i64,
        group_id: String,
        reward_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/story/finishStory（WAL op=107）。
    FinishStory {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #11：/charBuild/getSpCharMissionReward（WAL op=108）。
    SpCharMissionReward {
        uid: String,
        now: i64,
        char_id: String,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #11：/charBuild/addonStory/unlock（WAL op=109）。
    AddonStoryUnlock {
        uid: String,
        now: i64,
        char_id: String,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/syncNormalGacha（WAL op=110）。
    RecruitSync {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/cancelNormalGacha（WAL op=111）。
    RecruitCancel {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/buyRecruitSlot（WAL op=112）。
    RecruitBuySlot {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/normalGacha（WAL op=113）。
    RecruitNormal {
        uid: String,
        now: i64,
        slot_id: i64,
        tag_list: Vec<i64>,
        duration: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/boostNormalGacha（WAL op=114）。
    RecruitBoost {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/finishNormalGacha（WAL op=115）。
    RecruitFinish {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/refreshTags（WAL op=116）。
    RecruitRefreshTags {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #13：/retro/unlockRetroBlock（WAL op=117）。
    RetroUnlockBlock {
        uid: String,
        now: i64,
        retro_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #13：/retro/getRetroTrailReward（WAL op=118）。
    RetroTrailReward {
        uid: String,
        now: i64,
        retro_id: String,
        reward_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward {
        uid: String,
        now: i64,
        retro_id: String,
        activity_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/getBreakReward（WAL op=119）。
    CampaignBreakReward {
        uid: String,
        now: i64,
        stage_id: String,
        index_list: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/getExMissionReward（WAL op=120）。
    CampaignExMissionReward {
        uid: String,
        now: i64,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/battleSweep（WAL op=121）。
    CampaignBattleSweep {
        uid: String,
        now: i64,
        stage_id: String,
        item_id: String,
        inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/campaignV2/battleStart（WAL op=194）。
    CampaignV2BattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/campaignV2/battleFinish（WAL op=195；命中凭证且结算成功才记）。
    CampaignV2BattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/quest/battleStart（WAL op=196）。
    QuestBattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        native_assist: Option<NativeQuestAssist>,
        is_replay: bool,
        is_retro: bool,
        six_star_tags: Option<Vec<String>>,
        auto_deploy: Option<dtnext_rules::battle::continuous::AutoDeploy>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/quest/battleContinue。
    QuestBattleContinue {
        uid: String,
        now: i64,
        data: String,
        battle_data: Option<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/quest/battleFinish（WAL op=197）。
    QuestBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        battle_data: Option<serde_json::Value>,
        lone_trail_entry: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /charBuild/addonStage/battleStart（WAL op=208；悖论模拟 mem_ 关卡）。
    CharBuildAddonBattleStart {
        uid: String,
        now: i64,
        char_id: String,
        stage_id: Option<String>,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /charBuild/addonStage/battleFinish（WAL op=209）。
    CharBuildAddonBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /quest/getBattleReplay（只读，不写 WAL）。
    QuestGetBattleReplay {
        uid: String,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /quest/saveBattleReplay（WAL op=198）。
    QuestSaveBattleReplay {
        uid: String,
        now: i64,
        battle_id: String,
        battle_replay: String,
        reply: oneshot::Sender<ShardResult>,
    },
    Act5D1 {
        uid: String,
        now: i64,
        action: Act5D1Action,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 初代危机合约使用独立开战凭证。
    RuneArchiveBattleStart {
        uid: String,
        now: i64,
        request: dtnext_contract::request::RuneStartBattleRequest,
        reply: oneshot::Sender<ShardResult>,
    },
    RuneArchiveBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    Act12Side {
        uid: String,
        now: i64,
        command: Act12SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act24Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act24SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Arcade {
        uid: String,
        now: i64,
        command: ArcadeCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    TeamQuest {
        uid: String,
        now: i64,
        activity_id: String,
        command: TeamQuestCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    BossRush {
        uid: String,
        now: i64,
        activity_id: String,
        command: BossRushCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act42D0 {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act42D0Command,
        reply: oneshot::Sender<ShardResult>,
    },
    Act12D6 {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act12D6Command,
        reply: oneshot::Sender<ShardResult>,
    },
    ActDp {
        uid: String,
        now: i64,
        command: ActDpCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Halfidle {
        uid: String,
        now: i64,
        activity_id: String,
        command: dtnext_rules::halfidle::Action,
        reply: oneshot::Sender<ShardResult>,
    },
    Football {
        uid: String,
        now: i64,
        activity_id: String,
        command: FootballCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Interlock {
        uid: String,
        now: i64,
        activity_id: String,
        command: InterlockCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    ArkOdc {
        uid: String,
        now: i64,
        command: ArkOdcCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act9D0ReadNews {
        uid: String,
        now: i64,
        activity_id: String,
        news_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    Act13Side {
        uid: String,
        now: i64,
        activity_id: String,
        action: Act13SideAction,
        reply: oneshot::Sender<ShardResult>,
    },
    Act17Side {
        uid: String,
        now: i64,
        group_id: String,
        command: Act17SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act21Side {
        uid: String,
        now: i64,
        group_id: String,
        command: Act21SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act25Side {
        uid: String,
        now: i64,
        edition: String,
        command: Act25SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act45Side {
        uid: String,
        now: i64,
        activity_id: String,
        action: Act45SideAction,
        reply: oneshot::Sender<ShardResult>,
    },
    Act29Side {
        uid: String,
        now: i64,
        act_id: String,
        command: Act29SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act20SideExhibitionProfile {
        uid: String,
        activity_id: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    Act20Side {
        uid: String,
        now: i64,
        command: crate::Act20SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act3D0 {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act3D0Command,
        reply: oneshot::Sender<ShardResult>,
    },
    Act3D0GachaInfo {
        uid: String,
        now: i64,
        activity_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    Act5D0ClaimReward {
        uid: String,
        now: i64,
        activity_id: String,
        reward_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    StoryCollectionLegacy {
        uid: String,
        now: i64,
        activity_id: String,
        command: StoryCollectionLegacyCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act35Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act35SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act36SideClaim {
        uid: String,
        now: i64,
        activity_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    Act38Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act38SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    FireworkWorkshop {
        uid: String,
        now: i64,
        command: FireworkWorkshopCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act42Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act42SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act44Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act44SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act27Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: crate::Act27SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act54Side {
        uid: String,
        now: i64,
        activity_id: String,
        command: Act54SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act46Side {
        uid: String,
        now: i64,
        command: Act46SideCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    Act55SideSettleGame {
        uid: String,
        now: i64,
        activity_id: String,
        newspaper_id: String,
        cards: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getChainLogInReward（WAL op=122）。
    ActivityChainLogInReward {
        uid: String,
        now: i64,
        index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getChainLogInFinalRewards（WAL op=123）。
    ActivityChainLogInFinalRewards {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    BackflowNativeReward {
        uid: String,
        now: i64,
        action: dtnext_rules::backflow::NativeRewardClaim,
        reply: oneshot::Sender<ShardResult>,
    },
    BackflowClaim {
        uid: String,
        now: i64,
        kind: String,
        id: Option<String>,
        index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getOpenServerCheckInReward（WAL op=124）。
    ActivityOpenServerCheckInReward {
        uid: String,
        now: i64,
        index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 活动登录与签到领取；响应字段按契约路由路径决定。
    ActivityCheckin {
        uid: String,
        now: i64,
        path: String,
        body: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/invite/switchInviteAccept（WAL op=125）。
    InviteSwitchAccept {
        uid: String,
        now: i64,
        invite_type: String,
        invite_id: String,
        operate: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/mailCollection/getList（只读，取内容包邮件收藏 id 列表）。
    MailCollectionSnapshot {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #16：/templateTrap/setTrapSquad（WAL op=127）。
    TemplateTrapSetSquad {
        uid: String,
        now: i64,
        trap_domain_id: Option<String>,
        trap_squad: Option<Vec<String>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 愚人节动态活动接口；由分片统一准备状态并提交分区收据。
    AprilFoolCommand {
        uid: String,
        now: i64,
        family: String,
        action: String,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #16：/performanceStory/startStory（WAL op=128）。
    PerformanceStoryStart {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakSeasonRecord {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #17：/depot/getVoucherDetail（只读；凭证详情 + delta）。
    DepotVoucherDetail {
        uid: String,
        now: i64,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/getCharGachaVoucherDetail（只读；干员凭证池 + delta）。
    DepotCharGachaInfo {
        uid: String,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/getMaterialVoucherDetail（只读；材料凭证池 + delta）。
    DepotMaterialInfo {
        uid: String,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/voucherGacha（WAL op=129；从凭证池选一个指定条目）。
    DepotVoucherGacha {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        char_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useCharGachaVoucher（WAL op=130；随机发放池内一个干员）。
    DepotUseCharVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useMaterialVoucher（WAL op=131；随机发放 count 个材料）。
    DepotUseMaterialVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useFullPotentialItem（WAL op=132；把目标干员潜能提到上限）。
    DepotUseFullPotential {
        uid: String,
        now: i64,
        item_id: String,
        char_inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useOptionVoucher（WAL op=133；按白名单发放选项凭证选择）。
    DepotUseOptionVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        voucher_count: Option<i64>,
        choices: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/createGame
    TowerCreateGame {
        uid: String,
        now: i64,
        tower: String,
        is_hard: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/initGodCard
    TowerInitGodCard {
        uid: String,
        now: i64,
        god_card_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/initGame
    TowerInitGame {
        uid: String,
        now: i64,
        strategy: String,
        tactical: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/initCard
    TowerInitCard {
        uid: String,
        now: i64,
        slots: serde_json::Value,
        assist: serde_json::Value,
        resolved_assists: Vec<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/battleStart
    TowerBattleStart {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/battleFinish
    TowerBattleFinish {
        uid: String,
        now: i64,
        data: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/recruit
    TowerRecruit {
        uid: String,
        now: i64,
        group_id: String,
        char_id: String,
        give_up: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/chooseSubGodCard
    TowerChooseSubGodCard {
        uid: String,
        now: i64,
        sub_god_card_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/settleGame
    TowerSettleGame {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/layerReward
    TowerLayerReward {
        uid: String,
        now: i64,
        tower: Option<String>,
        layers: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/seasonMissonsAward
    TowerSeasonMissionAward {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /tower/sweepGame
    TowerSweepGame {
        uid: String,
        now: i64,
        tower: Option<String>,
        is_hard: Option<bool>,
        item_id: Option<String>,
        inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/* 列表投影（只读；kind 选商店）。
    ShopList {
        uid: String,
        now: i64,
        kind: String,
        char_id_list: Option<Vec<String>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/getGoodPurchaseState（只读；请求 goodIdMap 原样下传）。
    ShopPurchaseState {
        uid: String,
        good_id_map: Option<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/getCashGoodPurchaseResult（只读）。
    ShopCashPurchaseResult {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/checkForbidden（只读；CS PlayerCheckForbiddenResult）。
    ShopCheckForbidden {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buy*Good 同构商店购买（WAL op 由 kind 决定：146..153）。
    ShopBuyGood {
        uid: String,
        now: i64,
        kind: String,
        good_id: String,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyCashGood（WAL op=154；默认开关关闭时业务拒绝）。
    ShopBuyCashGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyFurniGood（WAL op=155）。
    ShopBuyFurniGood {
        uid: String,
        now: i64,
        good_id: String,
        buy_count: i64,
        cost_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyFurniGroup（WAL op=156；全成或全败）。
    ShopBuyFurniGroup {
        uid: String,
        now: i64,
        group_id: Option<String>,
        goods: serde_json::Value,
        cost_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buySkinGood（WAL op=157；响应只有 delta）。
    ShopBuySkinGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGachaSkinGood（WAL op=158；无盲盒数据时业务拒绝）。
    ShopBuyGachaSkinGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGPGood（WAL op=159；默认开关关闭时业务拒绝）。
    ShopBuyGpGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGPGoodWithTicket（WAL op=160）。
    ShopBuyGpGoodWithTicket {
        uid: String,
        now: i64,
        good_id: String,
        ticket_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/decomposePotentialItem|decomposeClassicPotentialItem（WAL op=161/162）。
    ShopDecomposePotential {
        uid: String,
        now: i64,
        classic: bool,
        char_inst_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/useVoucherSkin（WAL op=163；响应只有 delta）。
    ShopUseVoucherSkin {
        uid: String,
        now: i64,
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #20：/crisis/getInfo（WAL op=164；仅 dirty 记）。
    CrisisGetInfo {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/battleStart（WAL op=165）。
    CrisisBattleStart {
        uid: String,
        now: i64,
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/battleFinish（WAL op=166）。
    CrisisBattleFinish {
        uid: String,
        now: i64,
        data: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/challengeRewardTask|Point|All（WAL op=167/168/169）。
    CrisisChallengeReward {
        uid: String,
        now: i64,
        season_id: String,
        task_id: Option<String>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/getGoodList（WAL op=170）。
    CrisisGetGoodList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/buyGoods（WAL op=171）。
    CrisisBuyGoods {
        uid: String,
        now: i64,
        good_id: String,
        count: i64,
        perm: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/getAllItems（WAL op=172）。
    CrisisGetAllItems {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/unlockMapRank（WAL op=173）。
    CrisisUnlockMapRank {
        uid: String,
        now: i64,
        map_id: String,
        level: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/unlockRune（WAL op=174）。
    CrisisUnlockRune {
        uid: String,
        now: i64,
        season_id: String,
        stage_id: Option<String>,
        rune_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/getInfo（WAL op=175；仅 dirty 记）。
    CrisisV2GetInfo {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/battleStart（WAL op=176）。
    CrisisV2BattleStart {
        uid: String,
        now: i64,
        map_id: String,
        rune_slots: Vec<String>,
        squad: serde_json::Value,
        assist: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /crisisV2/battleFinish（WAL op=177）。
    CrisisV2BattleFinish {
        uid: String,
        now: i64,
        encrypted: String,
        battle_data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    CrisisV2GetSnapshot {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/getGoodList（WAL op=179）。
    CrisisV2GetGoodList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/buyGood（WAL op=180）。
    CrisisV2BuyGood {
        uid: String,
        now: i64,
        good_id: String,
        count: i64,
        perm: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/confirmMissions（WAL op=181）。
    CrisisV2ConfirmMissions {
        uid: String,
        now: i64,
        map_id: Option<String>,
        missions: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/advancedGacha（高级寻访单抽；WAL op=182）。
    GachaAdvanced {
        uid: String,
        now: i64,
        pool_id: String,
        use_tkt: i64,
        item_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/tenAdvancedGacha（高级寻访十连；WAL op=183）。
    GachaTenAdvanced {
        uid: String,
        now: i64,
        pool_id: String,
        use_tkt: i64,
        item_list: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/getPoolDetail（卡池详情；只读）。
    GachaPoolDetail {
        uid: String,
        pool_id: String,
        group_type: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/choosePoolUp（选择卡池 UP；WAL op=184）。
    GachaChoosePoolUp {
        uid: String,
        now: i64,
        pool_id: String,
        choose_char: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/getFreeChar（限定池 300 抽赠送；WAL op=185）。
    GachaFreeChar {
        uid: String,
        now: i64,
        pool_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/battleStart（重构符文战斗上下文；WAL op=186）。
    RecalRuneBattleStart {
        uid: String,
        now: i64,
        season_id: String,
        stage_id: String,
        runes: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/battleFinish（计分/通关/最高分；WAL op=187）。
    RecalRuneBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/gainSeasonReward（赛季奖励；WAL op=188）。
    RecalRuneSeasonReward {
        uid: String,
        now: i64,
        season_id: String,
        reward_type: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    /// /templateShop/getGoodList（只读；op189 仅供历史 WAL）。
    TemplateShopGetGoodList {
        uid: String,
        now: i64,
        shop_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #23：/templateShop/buyGood（WAL op=190）。
    TemplateShopBuyGood {
        uid: String,
        now: i64,
        shop_id: String,
        good_id: String,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    ExternalPay {
        now: i64,
        command: crate::ExternalPayCommand,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #24：/pay/getUnconfirmedOrderIdList（只读）。
    PayGetUnconfirmedOrderIdList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #24：/pay/createOrder（只写订单文件，不记 WAL）。
    PayCreateOrder {
        uid: String,
        now: i64,
        store_id: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #24：/pay/confirmOrder（发货成功 WAL op=191）。
    PayConfirmOrder {
        uid: String,
        now: i64,
        order_id: String,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #25：/trainingGround/battleStart（校验关卡并记录战斗凭证；WAL op=192）。
    TrainingGroundBattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #25：/trainingGround/battleFinish（按凭证结算首通；WAL op=193）。
    TrainingGroundBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        is_cheat: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },

    VecBreakChangeBuff {
        uid: String,
        now: i64,
        activity_id: String,
        buff_list: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakSetDefend {
        uid: String,
        now: i64,
        version: VecBreakVersion,
        activity_id: String,
        stage_id: String,
        squad_slots: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakDefendStart {
        uid: String,
        now: i64,
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakDefendFinish {
        uid: String,
        now: i64,
        data: String,
        battle_data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakOffenseStart {
        uid: String,
        now: i64,
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakOffenseFinish {
        uid: String,
        now: i64,
        data: String,
        battle_data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakOriginalStart {
        uid: String,
        now: i64,
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    VecBreakOriginalFinish {
        uid: String,
        now: i64,
        data: String,
        battle_data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 集成战略领域命令；业务参数由命令携带，uid 与业务时间由外层统一管理。
    Rlv2 {
        uid: String,
        now: i64,
        command: Rlv2Command,
        reply: oneshot::Sender<ShardResult>,
    },
    SandboxV2 {
        uid: String,
        now: i64,
        action: dtnext_rules::sandbox_v2::Action,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    SandboxV3 {
        uid: String,
        now: i64,
        action: dtnext_rules::sandbox_v3::Action,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    AutoChess {
        uid: String,
        now: i64,
        action: &'static str,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    AutoChessVerify1 {
        uid: String,
        now: i64,
        action: &'static str,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    EnemyDuelCommand {
        uid: String,
        now: i64,
        action: String,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    MultiplayVerify2 {
        uid: String,
        now: i64,
        action: dtnext_rules::multiplay_verify2::Action,
        args: serde_json::Value,
        reply: tokio::sync::oneshot::Sender<ShardResult>,
    },
    MultiplayV3 {
        uid: String,
        now: i64,
        action: dtnext_rules::multiplay_v3::Action,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    Multiplay {
        uid: String,
        now: i64,
        action: dtnext_rules::multiplay::Action,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    Arkhub {
        uid: String,
        now: i64,
        command: crate::ArkhubCommand,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 形艺特辑业务与缩略图读取不推进无关周期。
    GalleryCommand {
        uid: String,
        now: i64,
        action: String,
        args: serde_json::Value,
        thumbnail: Option<String>,
        origin: String,
        reply: oneshot::Sender<ShardResult>,
    },
    GalleryThumbnail {
        uid: String,
        leaf_id: String,
        version: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 优雅关停：写最终快照、关闭日志后退出线程。
    Shutdown { reply: std::sync::mpsc::Sender<()> },
}

impl ShardRequest {
    /// 普通玩家请求的业务时钟；无业务时间的请求不推进周期。
    /// 穷尽匹配确保新增请求必须显式选择周期策略。
    pub(super) fn mission_period_context(&self) -> Option<(&str, i64)> {
        match self {
            Self::SyncData { uid, ts: now, .. }
            | Self::SyncStatus { uid, ts: now, .. }
            | Self::SyncPushMessage { uid, ts: now, .. }
            | Self::BuildingSync { uid, ts: now, .. }
            | Self::EditNameCard { uid, now, .. }
            | Self::SettleManufacture { uid, now, .. }
            | Self::SettleRecycleRoom { uid, now, .. }
            | Self::BoostRecycleRoom { uid, now, .. }
            | Self::AssignChar { uid, now, .. }
            | Self::BatchChangeWorkChar { uid, now, .. }
            | Self::BatchRestChar { uid, now, .. }
            | Self::UseOnePresetQueue { uid, now, .. }
            | Self::AddPresetQueue { uid, now, .. }
            | Self::DeletePresetQueue { uid, now, .. }
            | Self::EditPresetQueue { uid, now, .. }
            | Self::ChangeManufactureSolution { uid, now, .. }
            | Self::BuildRoom { uid, now, .. }
            | Self::UpgradeRoom { uid, now, .. }
            | Self::CompleteUpgradeRoom { uid, now, .. }
            | Self::DegradeRoom { uid, now, .. }
            | Self::ChangeBgm { uid, now, .. }
            | Self::SetBuildingAssist { uid, now, .. }
            | Self::BuyLabor { uid, now, .. }
            | Self::SetPrivateDormOwner { uid, now, .. }
            | Self::CleanRoomSlot { uid, now, .. }
            | Self::UseItem { uid, now, .. }
            | Self::WorkshopSynthesis { uid, now, .. }
            | Self::SettleSale { uid, now, .. }
            | Self::DeliveryOrder { uid, now, .. }
            | Self::DeliveryBatchOrder { uid, now, .. }
            | Self::AccelerateOrder { uid, now, .. }
            | Self::Clue { uid, now, .. }
            | Self::GainIntimacy { uid, now, .. }
            | Self::GainAllIntimacy { uid, now, .. }
            | Self::GainAssistIntimacy { uid, now, .. }
            | Self::ConfirmPrivateDormIntimacy { uid, now, .. }
            | Self::GetAssistReport { uid, now, .. }
            | Self::UpgradeDiyLevel { uid, now, .. }
            | Self::ChangeStrategy { uid, now, .. }
            | Self::ChangeSaleSolution { uid, now, .. }
            | Self::DeleteOrder { uid, now, .. }
            | Self::WorkshopDecomposition { uid, now, .. }
            | Self::ChangePresetName { uid, now, .. }
            | Self::SaveDiyPresetSolution { uid, now, .. }
            | Self::ChangeDiySolution { uid, now, .. }
            | Self::EditLockQueue { uid, now, .. }
            | Self::AccelerateSolution { uid, now, .. }
            | Self::UpgradeSpecialization { uid, now, .. }
            | Self::CompleteUpgradeSpecialization { uid, now, .. }
            | Self::SetPushFlag { uid, now, .. }
            | Self::VisitBuilding { uid, now, .. }
            | Self::SetAssistCharList { uid, now, .. }
            | Self::SetCardShowMedal { uid, now, .. }
            | Self::ReceiveSocialPoint { uid, now, .. }
            | Self::ChangeSecretary { uid, now, .. }
            | Self::ChangeAvatar { uid, now, .. }
            | Self::ChangeResume { uid, now, .. }
            | Self::BindNickName { uid, now, .. }
            | Self::UseRenameCard { uid, now, .. }
            | Self::BuyAp { uid, now, .. }
            | Self::ExchangeDiamondShard { uid, now, .. }
            | Self::UseItems { uid, now, .. }
            | Self::ConfirmActivityMission { uid, now, .. }
            | Self::DefaultActivityShopInfo { uid, now, .. }
            | Self::DefaultActivityExchangeShop { uid, now, .. }
            | Self::ClaimCollectionRewards { uid, now, .. }
            | Self::MainlineBp { uid, now, .. }
            | Self::FifthAnniv { uid, now, .. }
            | Self::ConfirmMission { uid, now, .. }
            | Self::ConfirmMissionList { uid, now, .. }
            | Self::AutoConfirmMissions { uid, now, .. }
            | Self::ConfirmMissionGroup { uid, now, .. }
            | Self::ConfirmMultiGroupMissionList { uid, now, .. }
            | Self::ExchangeMissionRewards { uid, now, .. }
            | Self::SetDefaultSkill { uid, now, .. }
            | Self::UpgradeSkill { uid, now, .. }
            | Self::ChangeCharSkin { uid, now, .. }
            | Self::ChangeCharTemplate { uid, now, .. }
            | Self::ChangeSkinSpState { uid, now, .. }
            | Self::BoostPotential { uid, now, .. }
            | Self::SetCharVoiceLan { uid, now, .. }
            | Self::BatchSetCharVoiceLan { uid, now, .. }
            | Self::ChangeMarkStar { uid, now, .. }
            | Self::UpgradeChar { uid, now, .. }
            | Self::EvolveChar { uid, now, .. }
            | Self::EvolveCharUseItem { uid, now, .. }
            | Self::UpgradeCharLevelMaxUseItem { uid, now, .. }
            | Self::UpgradeSpecializedSkillUseItem { uid, now, .. }
            | Self::SetEquipment { uid, now, .. }
            | Self::UnlockEquipment { uid, now, .. }
            | Self::UpgradeEquipment { uid, now, .. }
            | Self::SetHomeTheme { uid, now, .. }
            | Self::SetBackground { uid, now, .. }
            | Self::BindBirthday { uid, now, .. }
            | Self::ConfirmShareMission { uid, now, .. }
            | Self::SetFriendPrivate { uid, now, .. }
            | Self::SetLowPower { uid, now, .. }
            | Self::NpcAudioChangeLan { uid, now, .. }
            | Self::CharRotationSetPresetRandom { uid, now, .. }
            | Self::CharRotationSetCurrent { uid, now, .. }
            | Self::CharRotationCreatePreset { uid, now, .. }
            | Self::CharRotationDeletePreset { uid, now, .. }
            | Self::CharRotationUpdatePreset { uid, now, .. }
            | Self::MailGrantItems { uid, now, .. }
            | Self::MailMeta { uid, now, .. }
            | Self::MailList { uid, now, .. }
            | Self::MailReceive { uid, now, .. }
            | Self::MailReceiveAll { uid, now, .. }
            | Self::MailRemoveAll { uid, now, .. }
            | Self::SquadFormation { uid, now, .. }
            | Self::ChangeSquadName { uid, now, .. }
            | Self::UnlockStageFog { uid, now, .. }
            | Self::UnlockHideStage { uid, now, .. }
            | Self::EditStageSixStarTag { uid, now, .. }
            | Self::ConfirmSixStarReward { uid, now, .. }
            | Self::FinishStoryStage { uid, now, .. }
            | Self::GetMainlineCache { uid, now, .. }
            | Self::GetCowLevelReward { uid, now, .. }
            | Self::GetMainlineRecordRewards { uid, now, .. }
            | Self::Reslock { uid, now, .. }
            | Self::MedalReward { uid, now, .. }
            | Self::CheckIn { uid, now, .. }
            | Self::UserRecvLongTermCheckInReward { uid, now, .. }
            | Self::CgAddCollection { uid, now, .. }
            | Self::CgRemoveCollection { uid, now, .. }
            | Self::MainlineClueUnlock { uid, now, .. }
            | Self::MainlineClueRead { uid, now, .. }
            | Self::MainlineClueRewards { uid, now, .. }
            | Self::UnlockSpecialOperatorNode { uid, now, .. }
            | Self::PinSpecialOperator { uid, now, .. }
            | Self::TeamCollectionReward { uid, now, .. }
            | Self::StoryReviewMarkAcceKnown { uid, now, .. }
            | Self::StoryReviewRead { uid, now, .. }
            | Self::StoryReviewUnlock { uid, now, .. }
            | Self::StoryReviewRewardGroup { uid, now, .. }
            | Self::StoryReviewTrailReward { uid, now, .. }
            | Self::FinishStory { uid, now, .. }
            | Self::SpCharMissionReward { uid, now, .. }
            | Self::AddonStoryUnlock { uid, now, .. }
            | Self::RecruitSync { uid, now, .. }
            | Self::RecruitCancel { uid, now, .. }
            | Self::RecruitBuySlot { uid, now, .. }
            | Self::RecruitNormal { uid, now, .. }
            | Self::RecruitBoost { uid, now, .. }
            | Self::RecruitFinish { uid, now, .. }
            | Self::RecruitRefreshTags { uid, now, .. }
            | Self::RetroUnlockBlock { uid, now, .. }
            | Self::RetroTrailReward { uid, now, .. }
            | Self::RetroPassReward { uid, now, .. }
            | Self::CampaignBreakReward { uid, now, .. }
            | Self::CampaignExMissionReward { uid, now, .. }
            | Self::CampaignBattleSweep { uid, now, .. }
            | Self::CampaignV2BattleStart { uid, now, .. }
            | Self::CampaignV2BattleFinish { uid, now, .. }
            | Self::QuestBattleStart { uid, now, .. }
            | Self::QuestBattleContinue { uid, now, .. }
            | Self::QuestBattleFinish { uid, now, .. }
            | Self::CharBuildAddonBattleStart { uid, now, .. }
            | Self::CharBuildAddonBattleFinish { uid, now, .. }
            | Self::QuestSaveBattleReplay { uid, now, .. }
            | Self::Act12Side { uid, now, .. }
            | Self::Act24Side { uid, now, .. }
            | Self::Arcade { uid, now, .. }
            | Self::TeamQuest { uid, now, .. }
            | Self::BossRush { uid, now, .. }
            | Self::Act42D0 { uid, now, .. }
            | Self::Act12D6 { uid, now, .. }
            | Self::ActDp { uid, now, .. }
            | Self::Halfidle { uid, now, .. }
            | Self::Football { uid, now, .. }
            | Self::Interlock { uid, now, .. }
            | Self::Act9D0ReadNews { uid, now, .. }
            | Self::Act13Side { uid, now, .. }
            | Self::Act17Side { uid, now, .. }
            | Self::Act21Side { uid, now, .. }
            | Self::Act25Side { uid, now, .. }
            | Self::Act45Side { uid, now, .. }
            | Self::Act29Side { uid, now, .. }
            | Self::Act20Side { uid, now, .. }
            | Self::Act3D0 { uid, now, .. }
            | Self::Act5D0ClaimReward { uid, now, .. }
            | Self::StoryCollectionLegacy { uid, now, .. }
            | Self::Act35Side { uid, now, .. }
            | Self::Act36SideClaim { uid, now, .. }
            | Self::Act38Side { uid, now, .. }
            | Self::FireworkWorkshop { uid, now, .. }
            | Self::Act42Side { uid, now, .. }
            | Self::Act44Side { uid, now, .. }
            | Self::Act27Side { uid, now, .. }
            | Self::Act54Side { uid, now, .. }
            | Self::ArkOdc { uid, now, .. }
            | Self::Act55SideSettleGame { uid, now, .. }
            | Self::Act46Side { uid, now, .. }
            | Self::ActivityChainLogInReward { uid, now, .. }
            | Self::ActivityChainLogInFinalRewards { uid, now, .. }
            | Self::BackflowClaim { uid, now, .. }
            | Self::BackflowNativeReward { uid, now, .. }
            | Self::ActivityOpenServerCheckInReward { uid, now, .. }
            | Self::ActivityCheckin { uid, now, .. }
            | Self::InviteSwitchAccept { uid, now, .. }
            | Self::TemplateTrapSetSquad { uid, now, .. }
            | Self::PerformanceStoryStart { uid, now, .. }
            | Self::AprilFoolCommand { uid, now, .. }
            | Self::VecBreakSeasonRecord { uid, now, .. }
            | Self::DepotVoucherGacha { uid, now, .. }
            | Self::DepotUseCharVoucher { uid, now, .. }
            | Self::DepotUseMaterialVoucher { uid, now, .. }
            | Self::DepotUseFullPotential { uid, now, .. }
            | Self::DepotUseOptionVoucher { uid, now, .. }
            | Self::TowerCreateGame { uid, now, .. }
            | Self::TowerInitGodCard { uid, now, .. }
            | Self::TowerInitGame { uid, now, .. }
            | Self::TowerInitCard { uid, now, .. }
            | Self::TowerBattleStart { uid, now, .. }
            | Self::TowerBattleFinish { uid, now, .. }
            | Self::TowerRecruit { uid, now, .. }
            | Self::TowerChooseSubGodCard { uid, now, .. }
            | Self::TowerSettleGame { uid, now, .. }
            | Self::TowerLayerReward { uid, now, .. }
            | Self::TowerSeasonMissionAward { uid, now, .. }
            | Self::TowerSweepGame { uid, now, .. }
            | Self::ShopList { uid, now, .. }
            | Self::ShopBuyGood { uid, now, .. }
            | Self::ShopBuyCashGood { uid, now, .. }
            | Self::ShopBuyFurniGood { uid, now, .. }
            | Self::ShopBuyFurniGroup { uid, now, .. }
            | Self::ShopBuySkinGood { uid, now, .. }
            | Self::ShopBuyGachaSkinGood { uid, now, .. }
            | Self::ShopBuyGpGood { uid, now, .. }
            | Self::ShopBuyGpGoodWithTicket { uid, now, .. }
            | Self::ShopDecomposePotential { uid, now, .. }
            | Self::ShopUseVoucherSkin { uid, now, .. }
            | Self::CrisisBattleStart { uid, now, .. }
            | Self::CrisisChallengeReward { uid, now, .. }
            | Self::CrisisBuyGoods { uid, now, .. }
            | Self::CrisisUnlockMapRank { uid, now, .. }
            | Self::CrisisUnlockRune { uid, now, .. }
            | Self::CrisisV2BattleStart { uid, now, .. }
            | Self::CrisisV2BattleFinish { uid, now, .. }
            | Self::CrisisV2BuyGood { uid, now, .. }
            | Self::CrisisV2ConfirmMissions { uid, now, .. }
            | Self::GachaAdvanced { uid, now, .. }
            | Self::GachaTenAdvanced { uid, now, .. }
            | Self::GachaChoosePoolUp { uid, now, .. }
            | Self::GachaFreeChar { uid, now, .. }
            | Self::RecalRuneBattleStart { uid, now, .. }
            | Self::RecalRuneBattleFinish { uid, now, .. }
            | Self::RecalRuneSeasonReward { uid, now, .. }
            | Self::TemplateShopGetGoodList { uid, now, .. }
            | Self::TemplateShopBuyGood { uid, now, .. }
            | Self::PayGetUnconfirmedOrderIdList { uid, now, .. }
            | Self::PayCreateOrder { uid, now, .. }
            | Self::PayConfirmOrder { uid, now, .. }
            | Self::TrainingGroundBattleStart { uid, now, .. }
            | Self::TrainingGroundBattleFinish { uid, now, .. }
            | Self::VecBreakChangeBuff { uid, now, .. }
            | Self::VecBreakSetDefend { uid, now, .. }
            | Self::VecBreakDefendStart { uid, now, .. }
            | Self::VecBreakDefendFinish { uid, now, .. }
            | Self::VecBreakOffenseStart { uid, now, .. }
            | Self::VecBreakOffenseFinish { uid, now, .. }
            | Self::VecBreakOriginalStart { uid, now, .. }
            | Self::VecBreakOriginalFinish { uid, now, .. }
            | Self::SandboxV2 { uid, now, .. }
            | Self::SandboxV3 { uid, now, .. }
            | Self::Rlv2 { uid, now, .. } => Some((uid.as_str(), *now)),
            Self::AutoChess { .. }
            | Self::AutoChessVerify1 { .. }
            | Self::EnemyDuelCommand { .. }
            | Self::MultiplayV3 { .. }
            | Self::Multiplay { .. }
            | Self::MultiplayVerify2 { .. }
            | Self::Arkhub { .. }
            | Self::GalleryCommand { .. }
            | Self::GalleryThumbnail { .. }
            | Self::GetThumbnailUrl { .. }
            | Self::SocialPlayerIds { .. }
            | Self::ExternalPay { .. }
            | Self::BuildingVisitSnapshot { .. }
            | Self::SocialRead { .. }
            | Self::SocialCommand { .. }
            | Self::SocialProfile { .. }
            | Self::SocialFriendLimit { .. }
            | Self::MessageBoardSnapshot { .. }
            | Self::LockChar { .. }
            | Self::SellChar { .. }
            | Self::QuestAssistContext { .. }
            | Self::QuestCharProfessions { .. }
            | Self::MedalSetCustomData { .. }
            | Self::QuestGetBattleReplay { .. }
            | Self::Act20SideExhibitionProfile { .. }
            | Self::Act3D0GachaInfo { .. }
            | Self::MailCollectionSnapshot { .. }
            | Self::DepotVoucherDetail { .. }
            | Self::DepotCharGachaInfo { .. }
            | Self::DepotMaterialInfo { .. }
            | Self::ShopPurchaseState { .. }
            | Self::ShopCashPurchaseResult { .. }
            | Self::ShopCheckForbidden { .. }
            | Self::CrisisGetInfo { .. }
            | Self::CrisisBattleFinish { .. }
            | Self::CrisisGetGoodList { .. }
            | Self::CrisisGetAllItems { .. }
            | Self::CrisisV2GetInfo { .. }
            | Self::CrisisV2GetSnapshot { .. }
            | Self::CrisisV2GetGoodList { .. }
            | Self::GachaPoolDetail { .. }
            // 历史归档独立于普通任务、社交和跨日刷新；拒绝请求也不能推进这些状态。
            | Self::Act5D1 { .. }
            | Self::RuneArchiveBattleStart { .. }
            | Self::RuneArchiveBattleFinish { .. }
            | Self::CgGetCollection { .. }
            | Self::Shutdown { .. } => None,
        }
    }
}

/// 会客室/线索的单个操作（一个 WAL op 覆盖 11 个线索端点，payload 里带 op + 参数）。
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
    /// WAL payload（{"op":..., 参数 camelCase}），重放按同一形状反解。
    pub(super) fn to_payload(&self) -> serde_json::Value {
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

    /// 从 WAL payload 反解（缺字段 → None，重放时跳过这条记录）。
    pub(super) fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
        };
        match payload.get("op").and_then(|v| v.as_str())? {
            "daily" => Some(Self::Daily),
            "send" => Some(Self::Send {
                clue_id: text("clueId")?,
                friend_id: text("friendId")?,
            }),
            "sendAuto" => Some(Self::SendAuto),
            "receive" => Some(Self::Receive {
                clue_ids: payload
                    .get("clueIds")
                    .and_then(|v| v.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            "putBoard" => Some(Self::PutBoard {
                clue_id: text("clueId")?,
            }),
            "putBoardAuto" => Some(Self::PutBoardAuto),
            "takeBoard" => Some(Self::TakeBoard { ty: text("ty")? }),
            "deleteOwn" => Some(Self::DeleteOwn {
                clue_id: text("clueId")?,
            }),
            "deleteReceive" => Some(Self::DeleteReceive {
                clue_id: text("clueId")?,
            }),
            "box" => Some(Self::Box),
            "meetingReward" => Some(Self::MeetingReward),
            "messageBoardContent" => Some(Self::BoardContent),
            "confirmBoardReward" => Some(Self::ConfirmBoardReward),
            "startInfoShare" => Some(Self::StartInfoShare),
            "infoShareReward" => Some(Self::InfoShareReward {
                friend_count: payload.get("friendCount").and_then(|v| v.as_i64())?,
            }),
            _ => None,
        }
    }
}
