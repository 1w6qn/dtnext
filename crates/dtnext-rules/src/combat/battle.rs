//! 通用标准战斗内核（首个落地：/campaignV2/battleStart、/campaignV2/battleFinish）。
//!
//! 语义对齐参考实现 app/game/modules/battle/battle.ts（`BattleManager.begin` / `_finishDecrypted`
//! / `_settleStageState`）与 app/game/modules/campaignV2：
//!
//! - battleStart：`stage_table.Stages[stageId]` 取 ApCost/ApFailReturn/ExpGain/GoldGain/
//!   PassFavor/CompleteFavor/PracticeTicketCost/StageDropInfo.DisplayDetailRewards；演习券
//!   不足或理智不足一律按被拒（result=1 + 空 battleId）；通过后**开战即扣理智**（演习
//!   扣演习券），已存在关卡 `dungeon.stages[stageId].startTimes += 1`，新关卡补默认条目，
//!   并把战斗凭证写进 `dungeon.pendingBattle`（battleId/stageId/isPractice/apCharged/
//!   apFailReturn/practiceCost/loginTime/squad/ts）。
//! - battleFinish：用 battleStart 快照的 loginTime 解密战报（AES-128-CBC，key =
//!   md5("pM6Umv*^hVQuB6t&" + loginTime)，hex 载荷末 32 位为 IV），按 battleId 查凭证：
//!   缺凭证 / 战斗号不符 / 关卡不在表内 → result 0 空壳（不写档不发奖）；settled=1 →
//!   result 1 空壳；演习 → 关卡 state 0→1；失败（completeState=1）→ state 0→1 并按
//!   noCostCnt / ApFailReturn 返还理智（不超过 battleStart 实扣额 apCharged）；胜利
//!   （2/3）→ 推进 state（`PlayerStageState` 上限 COMPLETE=3，不回退）、completeTimes+1、
//!   首通奖励（DisplayDetailRewards 中 DropType∈{1,8} 的条目各 1 件）、经验/金币
//!   （completeState 2→×1、3→×1.2）、出战干员信赖（3 星 CompleteFavor，否则 PassFavor）、
//!   剿灭关（camp_ / camp_zone）击杀数计入 campaignsV2 并按周上限结算 4003 合成玉。
//!
//! 已知取舍（同步记录在 docs/design.md）：
//! - 战斗凭证落玩家存档 `dungeon.pendingBattle`（参考实现用账号库 battle_infos），客户端
//!   忽略未知附加键，WAL 可确定性重放；battleFinish 保留凭证并置 settled=1，重复提交
//!   同一 battleId 返回 result 1；
//! - 解锁链：胜利结算后按 StageTable.UnlockCondition 把「前置已满足且尚未入档」的关卡写入
//!   默认条目并回传 unlockStages（只从本次结算关卡出发）；主线推荐指针另按官方
//!   StageData.SlProgress 的唯一连续后继推进，缺号、重复序号或未满足条件时保留原值；
//! - 开放窗口：battleStart 用 `stage_table.StageValidInfo` 拒绝「窗口整段仍在未来」的关卡
//!   （未上线的活动关 / 新章节 / 突袭关）；有意**不**校验窗口结束，已结束的活动仍可游玩
//!   （私服定位，见 stage_not_open_yet 注释）；
//! - 掉落：按 DisplayDetailRewards 的 DropType 结算（2 普通→rewards、3 特殊→unusualRewards、
//!   4 额外→additionalRewards；Type=FURN 一律进 furnitureRewards；dt1/dt8 仍是首通奖励），
//!   OccurPercent 概率口径来自社区参考实现（非官服证据，见 tmp/s153/NOTES.md），实际发放
//!   结果写入 WAL 并按其重放（重放不再掷概率）；
//! - 未实现：unlockStagesObject（前置解锁分支的状态对象）、dropReward 的数量/稀有度加成/
//!   阶段修正（内容包 DisplayDetailRewards 无 Count 字段且无官服样本）、好友建议
//!   （suggestFriend 恒 false）、助战社交点、战斗记录留存；
//! - 玩家经验按 gamedata_const.PlayerExpMap/PlayerApMap 升级并补满理智（对齐
//!   kernel/inventory.ts 的 EXP_PLAYER 分支），但不发 upgradePlayer 相关事件；
//! - 未知关卡直接按被拒处理（参考实现对未知关卡回 result=0 最小骨架），避免客户端
//!   白嫖开局。

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::act20side::{self, battle as cart};
use crate::act27side::event as volcano;
use crate::act32side::{self, battle as crystal_arrow};
use crate::act3d0::battle as obsidian;
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;
use crate::ext::{ext_get, ext_set, EXT};
use crate::grant::{grant_rewards, item_type_name, RewardBundle};
use crate::item::grant_ap;
use crate::{GrantedItem, RuleError};

pub mod continuous;
pub mod drop_patterns;

pub use obsidian::{BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry};

/// 关卡表（StageTable.Stages）。
pub const STAGE_TABLE: &str = "stage_table";
pub const STAGES_CONTAINER: &str = "Stages";
/// ItemType 枚举名（StageDropInfo 的 Type 整数 → 类型名）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 关卡解锁条件完成度枚举名（StageData.UnlockCondition[].CompleteState）。
pub const UNLOCK_RANK_ENUM: &str = "enum__Torappu_PlayerBattleRank";
/// 关卡开局条件容器（`stage_table.StageStartConds`：stageId → requireChars/excludeAssists/isNotPass）。
pub const STAGE_START_CONDS_CONTAINER: &str = "StageStartConds";
/// 理智保护期容器（`stage_table.ApProtectZoneInfo`：zoneId → timeRanges）。
pub const AP_PROTECT_ZONE_CONTAINER: &str = "ApProtectZoneInfo";
/// 关卡开放窗口容器（`stage_table.StageValidInfo`：stageId → StartTs/EndTs）。
///
/// 内容包第一权威：2701 关有窗口（新章节 / 活动关 / 突袭关），957 关没有（主线老关、剿灭、
/// 资源关、悖论模拟等常驻内容）。官方客户端据此隐藏「尚未开放」的关卡；服务端在开战与剧情
/// 结算处同样拦下「整段窗口仍在未来」的关卡，拒绝形态与 UnlockCondition 一致（result 1 空壳、
/// 不扣理智、不落凭证、不写档）。
///
/// 有意**不**校验窗口结束：本仓定位是「已结束的活动仍可游玩」（真实官服存档里 2020-2021 的
/// 活动关大量 state=3 且继续可查），窗口只用来阻止「提前进入未上线内容」。
pub const STAGE_VALID_INFO_CONTAINER: &str = "StageValidInfo";
/// 玩家等级曲线（gamedata_const.PlayerExpMap / PlayerApMap）。
pub const GAME_DATA_TABLE: &str = "gamedata_const";
pub const GAME_DATA_CLASS: &str = "clz_Torappu_GameDataConsts";
pub const PLAYER_EXP_MAP: &str = "PlayerExpMap";
pub const PLAYER_AP_MAP: &str = "PlayerApMap";
/// 干员密录表（悖论模拟 mem_ 关卡不在 stage_table，只在这里收录）。
pub const HANDBOOK_TABLE: &str = "handbook_info_table";
pub const HANDBOOK_CLASS: &str = "clz_Torappu_HandbookInfoTable";
pub const HANDBOOK_STAGE_CONTAINER: &str = "HandbookStageData";
/// 手册解锁条件枚举名（`HandbookUnlockParam.UnlockType` → AWAKE / FAVOR / ...）。
pub const DATA_UNLOCK_TYPE_ENUM: &str = "enum__Torappu_DataUnlockType";
/// 玩家存档分区；战斗凭证/回放等附加键落在服务端专用分区 `dnExt`（见 crate::ext）。
pub const DUNGEON: &str = "dungeon";
pub const PENDING_BATTLE: &str = "pendingBattle";
/// 金币（4001 GOLD）与剿灭合成玉（4003 DIAMOND_SHD）。
pub const GOLD_ID: &str = "4001";
pub const GOLD_TYPE: &str = "GOLD";
pub const CAMPAIGN_DIAMOND_ID: &str = "4003";
pub const CAMPAIGN_DIAMOND_TYPE: &str = "DIAMOND_SHD";
/// 关卡 state：1 = 已尝试/失败过，2 = 通关（二星），3 = 三星通关（真实存档实证）。
///
/// 与客户端 `Torappu.PlayerStageState` 枚举一一对应：UNLOCKED=0 / PLAYED=1 / PASS=2 /
/// COMPLETE=3（CS 反编译只有 4 个成员，不存在 4）。参考实现里「completeState==4」的分支
/// 没有任何枚举/数据依据，本仓不落 4。
pub const FAIL_STATE: i64 = 1;
pub const COMPLETE_STATE: i64 = 3;
/// 首通奖励的掉落类型（DisplayDetailRewards.DropType）。
const FIRST_CLEAR_DROP_TYPES: [i64; 2] = [1, 8];
/// 新关卡默认条目的数值字段。
const DEFAULT_STAGE_FIELDS: [(&str, i64); 5] = [
    ("practiceTimes", 0),
    ("completeTimes", 0),
    ("startTimes", 0),
    ("state", 0),
    ("hasBattleReplay", 0),
];

/// 关卡静态配置的窄视图。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StandardBattleStage {
    pub stage_id: String,
    pub zone_id: String,
    pub ap_cost: i64,
    pub ap_fail_return: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub pass_favor: i64,
    pub complete_favor: i64,
    pub practice_ticket_cost: i64,
    /// 推荐战力（`StageData.DangerLevel`，如 "精英2 LV.30"；"-" 表示无提示）。
    pub danger_level: String,
    pub first_rewards: Vec<RewardBundle>,
    /// 普通/特殊/额外掉落（DisplayDetailRewards 的 DropType 2/3/4；首通 dt1/8 见 first_rewards）。
    pub drop_entries: Vec<StageDropEntry>,
    /// 关卡解锁条件（StageData.UnlockCondition：{StageId, CompleteState} 列表）：
    /// 要求 dungeon.stages[stageId].state >= completeState 才能开战。
    pub unlock_conditions: Vec<(String, i64)>,
}

/// DisplayDetailRewards 的一条可结算掉落（DropType NORMAL/SPECIAL/ADDITIONAL）。
///
/// 内容包只给 Type/Id/DropType/OccPercent 四个字段（不提供数量），因此每命中一次发 1 件；
/// 概率桶口径见 `drop_chance`（社区参考实现反推，非官服证据；见 tmp/s153/NOTES.md）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageDropEntry {
    pub drop_type: i64,
    pub occ_percent: i64,
    pub item_id: String,
    pub item_type: String,
}

/// 干员密录（悖论模拟）关卡的手册元数据。
///
/// `mem_` 前缀关卡不在 `stage_table.Stages`，只在
/// `handbook_info_table.HandbookStageData` 里收录；结算时手册还提供首通奖励
/// （`RewardItem`，如 4003 合成玉 200）与进度落点（`troop.addon.<charId>.stage`）。
#[derive(Debug, Clone, Default)]
pub struct ParadoxMeta {
    pub char_id: String,
    pub stage_id: String,
    pub zone_id: String,
    pub level_id: String,
    pub rewards: Vec<RewardBundle>,
    /// 手册解锁条件 `UnlockParam[AWAKE].UnlockParam1`（精英化阶段；0 = 无此条件）。
    pub unlock_phase: i64,
    /// 手册解锁条件 `UnlockParam[AWAKE].UnlockParam2`（等级）。
    pub unlock_level: i64,
    /// `StageGetTime`：手册关卡开放时间戳（0 = 不限制）。
    pub unlock_ts: i64,
}

/// 干员密录关卡通关后写入 `troop.addon.<charId>.stage.<stageId>` 的进度条目
/// （同时作为 WAL 重放载荷，重放不查静态表）。
#[derive(Debug, Clone, Default)]
pub struct ParadoxAddon {
    pub char_id: String,
    pub stage_id: String,
    pub value: Value,
}

impl StandardBattleStage {
    /// 剿灭关判定：关卡 id 或区域 id 以 camp 开头（StageType 字段常为 null，不依赖它）。
    pub fn is_campaign(&self) -> bool {
        self.stage_id.starts_with("camp_") || self.zone_id.starts_with("camp")
    }
}

/// battleStart 结果（battleId 由 shard 生成；被拒时为空串）。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct StandardBattleStartOutcome {
    pub result: i64,
    pub stage_id: String,
    pub battle_id: String,
    pub ap_charged: i64,
    pub practice_cost: i64,
    pub login_time: i64,
    pub ap_fail_return: i64,
    pub is_ap_protect: i64,
    pub in_ap_protect_period: bool,
    pub notify_power_score_not_enough_if_failed: bool,
    pub obsidian_entry: Option<ObsidianBattleEntry>,
}

/// battleFinish 结果（applied=false = 空壳响应，不写存档）。
#[derive(Debug, Clone, Default)]
pub struct StandardBattleFinishOutcome {
    pub act24side: crate::act24side::BattleRewards,
    pub interlock: crate::interlock::TrialDrops,
    pub act36side_entered: bool,
    pub act36side_unlock: crate::act36side::HandbookUnlock,
    pub trap_unlocks: Vec<act32side::TrapUnlock>,
    pub snow_trap_unlocks: Vec<act32side::TrapUnlock>,
    pub applied: bool,
    pub year5_settled: bool,
    pub fifth_anniv_settled: bool,
    pub result: i64,
    pub stage_id: Option<String>,
    pub complete_state: i64,
    pub is_practice: bool,
    pub campaign: bool,
    pub ap_fail_return: i64,
    pub item_return: Option<GrantedItem>,
    pub exp_scale: f64,
    pub gold_scale: f64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub first_clear: bool,
    pub state_after: i64,
    pub complete_times_delta: i64,
    pub no_cost_cnt: Option<i64>,
    pub first_rewards: Vec<GrantedItem>,
    /// 普通掉落（DropType NORMAL 命中；响应 rewards 的一部分，WAL 单列以免和合成金币重复）。
    pub drop_rewards: Vec<GrantedItem>,
    /// 特殊掉落（DropType SPECIAL 命中；响应 unusualRewards）。
    pub unusual_rewards: Vec<GrantedItem>,
    /// 额外掉落（DropType ADDITIONAL 命中；响应 additionalRewards）。
    pub additional_rewards: Vec<GrantedItem>,
    /// 家具掉落（Type=FURN 命中任意掉落池；响应 furnitureRewards）。
    pub furniture_rewards: Vec<GrantedItem>,
    pub rewards: Vec<GrantedItem>,
    pub favor_gain: i64,
    pub obsidian_favor_bonus: Vec<i64>,
    pub mainline_bp: bool,
    pub main_buff: bool,
    pub mainss: bool,
    pub kills: i64,
    pub campaign_gained: i64,
    pub campaign_fee_before: i64,
    pub campaign_fee_after: i64,
    pub campaign_kind: Option<i64>,
    /// 失败结算上报的遭遇敌人键（dexNav 用；WAL 重放需要）。
    pub enemies: Vec<String>,
    /// 失败结算是否真的推进了关卡 state（重放时决定是否写 dexNav）。
    pub write_dex: bool,
    /// battleStart 快照的编队（重放信赖结算用）。
    pub squad: Value,
    /// 悖论模拟（干员密录）关卡通关后写入的 troop.addon 进度条目；非手册关卡为 None。
    pub addon: Option<ParadoxAddon>,
    /// 本场战斗新达成的勋章 id（单场战斗统计类 + 累计型跨过目标；WAL 重放单独记 op）。
    pub medals: Vec<String>,
    /// 本场累计型勋章的计数增量 (counter_key, delta)（WAL 重放补记账）。
    pub medal_counters: Vec<(String, i64)>,
    /// 本场累计型勋章达成时冻结的 (medal_id, progress, target)（WAL 重放恢复 val）。
    pub medal_vals: Vec<(String, i64, i64)>,
    /// 本场推进的模组（uniequip）任务 (missionId, value, target)：WAL op 211 重放补写
    /// `equipment.missions`（见 crate::equipment_mission）。
    pub equip_missions: Vec<crate::equipment_mission::EquipMissionAdvance>,
    /// 本次通关新解锁的关卡 id（响应 unlockStages）。
    pub unlock_stages: Vec<String>,
    pub carving_unlock: Option<String>,
    pub informant_unlock: Option<String>,
    pub firework_unlocks: crate::act38side::Unlocks,
    pub gunsmith_push: Vec<Value>,
    pub newspaper_unlocks: crate::act55side::Unlocks,
    pub tarot: crate::act54side::Update,
    pub story_collection: bool,
    pub lone_trail_push: Vec<Value>,
    pub act45side_push: Vec<Value>,
    pub arkodc_push: Option<Value>,
    /// 活动关卡胜利时的每日事务命中；空列表仍要重放长期事务和信赖加成。
    pub act13side_daily_matches: Option<Vec<String>>,
    pub tuning_unlock: Option<String>,
    pub wolumonde_missions: Vec<(String, i64, i64)>,
    pub deepsea: Option<crate::act17side::BattleFacts>,
    pub act20side_missions: Vec<(String, i64, i64)>,
    /// 六星关卡本次新获得的推演分数（0 = 非六星关/演习/未提高等级）。
    pub six_star_gain: i64,
    /// 本场是否带助战干员（任务事件用；来自 battleStart 凭证）。
    pub assist_friend: bool,
    /// 本场是否代理作战（任务事件用；来自 battleStart 凭证）。
    pub is_replay: bool,
    /// 战报是否标记「自动代理被取消（手动接管）」（任务事件用）。
    pub auto_replay_cancelled: bool,
    /// 是否真的写了存档（false = 空壳/无写入）。
    pub changed: bool,
}

/// battleStart 落库参数（battleStart 与 WAL 重放共用）。
pub struct StartWrites<'a> {
    pub stage_id: &'a str,
    pub battle_id: &'a str,
    pub is_practice: bool,
    pub ap_charged: i64,
    pub ap_fail_return: i64,
    pub practice_cost: i64,
    pub login_time: i64,
    pub squad: &'a Value,
    pub ts: i64,
    /// 本场是否带助战干员（StageWithAssistChar 任务来源）。
    pub assist_friend: Option<&'a str>,
    /// 本场是否代理作战（StageWithReplay 任务来源）。
    pub is_replay: bool,
    pub obsidian_entry: Option<ObsidianBattleEntry>,
    pub escort_task: Option<&'a str>,
}

/// battleFinish 的 WAL 重放参数（不含静态表查询；经验曲线按 package 复算升级）。
pub struct FinishReplay<'a> {
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub is_practice: bool,
    pub campaign: bool,
    /// None preserves pre-audit WAL economics; Some pins the start-time campaign kind.
    pub campaign_kind: Option<i64>,
    pub ap_fail_return: i64,
    pub obsidian_ticket_refund: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub first_clear: bool,
    pub state_after: i64,
    pub complete_times_delta: i64,
    pub no_cost_cnt: Option<i64>,
    pub first_rewards: &'a [RewardBundle],
    /// 本场掉落（WAL payload 记录的实际入账结果；重放不再掷概率）。
    pub drop_rewards: &'a [RewardBundle],
    pub unusual_rewards: &'a [RewardBundle],
    pub additional_rewards: &'a [RewardBundle],
    pub furniture_rewards: &'a [RewardBundle],
    pub favor_gain: i64,
    pub obsidian_favor_bonus: &'a [i64],
    pub squad: &'a Value,
    pub kills: i64,
    pub enemies: &'a [String],
    pub write_dex: bool,
    /// 悖论模拟进度（重放直接写回 payload 原值，不再查静态表）。
    pub addon: Option<&'a ParadoxAddon>,
    /// 本场是否带助战干员（任务事件用）。
    pub assist_friend: bool,
    /// 本场是否代理作战（任务事件重放用）。
    pub is_replay: bool,
    /// 战报是否标记手动接管代理（任务事件重放用）。
    pub auto_replay_cancelled: bool,
    /// 已匹配的事务 ID，只在真实的长夜临光活动胜利时记录。
    pub act13side_daily_matches: Option<&'a [String]>,
}

// ---------------------------------------------------------------------------
// 存档小工具（dungeon 分区整对象读改写，与 campaign/tower 同口径）
// ---------------------------------------------------------------------------

/// OccurPercent 档位 → 命中百分比。
///
/// 枚举本身只给「频度词」（ALWAYS/ALMOST/USUAL/OFTEN/SOMETIMES/NEVER），具体数值取社区参考
/// 实现（DoctoratePy quest.py dropReward / DoctorateTs battle.ts dropReward）的同一套口径：
/// 75/40/15/3 与这些频度词吻合，但**不是官服证据**（见 tmp/s153/NOTES.md）。
fn drop_chance(drop_type: i64, occ_percent: i64) -> i64 {
    match occ_percent {
        0 => 100,
        1 if drop_type == 2 => 75,
        2 if drop_type == 2 => 40,
        3 => match drop_type {
            2 => 15,
            4 => 20,
            _ => 0,
        },
        4 => match drop_type {
            2 => 3,
            3 => 4,
            // ADDITIONAL + SOMETIMES 在参考实现里是最稀有档，取 1%。
            4 => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// 单条掉落的确定性随机值。
///
/// 种子 = battleId（每次开战唯一）+ stageId + 条目序号；同一场战斗内可复现，跨战斗随机。
pub(crate) fn seeded_stage_drop(battle_id: &str, stage_id: &str, index: usize) -> u64 {
    let index_bytes = (index as u64).to_le_bytes();
    let mut state: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in battle_id
        .as_bytes()
        .iter()
        .chain(stage_id.as_bytes().iter())
        .chain(index_bytes.iter())
    {
        state ^= u64::from(*byte);
        state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
    state ^= state >> 30;
    state = state.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    state ^= state >> 27;
    state = state.wrapping_mul(0x94d0_49bb_1331_11eb);
    state ^= state >> 31;
    state
}

/// 掷一关的 dt2/3/4 掉落，返回（普通, 特殊, 额外, 家具）四组待发放奖励。
fn roll_stage_drops(
    stage: &StandardBattleStage,
    battle_id: &str,
    rank: i64,
) -> (
    Vec<RewardBundle>,
    Vec<RewardBundle>,
    Vec<RewardBundle>,
    Vec<RewardBundle>,
) {
    let mut normal = Vec::new();
    let mut unusual = Vec::new();
    let mut additional = Vec::new();
    let mut furniture = Vec::new();
    let crystal_arrow_materials = rank == COMPLETE_STATE && act32side::stage_belongs(&stage.stage_id);
    for (index, entry) in stage.drop_entries.iter().enumerate() {
        let roll = seeded_stage_drop(battle_id, &stage.stage_id, index);
        let count = if crystal_arrow_materials && entry.drop_type == 2 {
            crystal_arrow::material_count(&stage.stage_id, &entry.item_id, roll)
        } else {
            None
        }
        .unwrap_or_else(|| {
            let chance = drop_chance(entry.drop_type, entry.occ_percent);
            i64::from(((roll % 100) as i64) < chance)
        });
        if count <= 0 {
            continue;
        }
        let bundle = RewardBundle::new(entry.item_id.clone(), count, entry.item_type.clone());
        if entry.item_type == "FURN" {
            furniture.push(bundle);
            continue;
        }
        match entry.drop_type {
            2 => normal.push(bundle),
            3 => unusual.push(bundle),
            4 => additional.push(bundle),
            _ => {}
        }
    }
    (normal, unusual, additional, furniture)
}

pub(crate) fn default_stage_state(stage_id: &str) -> Value {
    json!({
        "stageId": stage_id,
        "practiceTimes": 0,
        "completeTimes": 0,
        "startTimes": 0,
        "state": 0,
        "hasBattleReplay": 0,
        // 教学关（id 含 guide）首战免理智；其余关卡无免理智次数。
        "noCostCnt": if stage_id.contains("guide") { 1 } else { 0 },
    })
}

/// 读一次战斗涉及的关卡条目（只读这一条，不拉整个 260KB 的 dungeon 分区）。
/// 条目缺失时按默认值构造；缺失字段补默认值（教学关补 1 次免理智）。
pub(crate) fn read_stage_entry(state: &mut PlayerState, stage_id: &str) -> Value {
    let mut entry = match state.get(&[DUNGEON, "stages", stage_id]) {
        Some(value) if value.is_object() => value,
        _ => default_stage_state(stage_id),
    };
    if let Some(map) = entry.as_object_mut() {
        for (key, value) in DEFAULT_STAGE_FIELDS {
            if map.get(key).and_then(Value::as_i64).is_none() {
                map.insert(key.to_string(), json!(value));
            }
        }
        if map.get("noCostCnt").and_then(Value::as_i64).is_none() {
            let no_cost = if stage_id.contains("guide") { 1 } else { 0 };
            map.insert("noCostCnt".to_string(), json!(no_cost));
        }
    }
    entry
}

/// 写回一条关卡条目（只写这一条；delta 投影也只是 `stages.<id>` 这棵小子树）。
pub(crate) fn write_stage_entry(
    state: &mut PlayerState,
    stage_id: &str,
    entry: &Value,
) -> Result<(), RuleError> {
    state.set_value(&[DUNGEON, "stages", stage_id], entry.clone())?;
    Ok(())
}

/// 写一次战斗凭证（`dnExt.battle.pendingBattle`，只更新这个小子对象）。
fn write_pending_battle(state: &mut PlayerState, pending: &Value) -> Result<(), RuleError> {
    ext_set(state, &["battle", PENDING_BATTLE], pending.clone())?;
    Ok(())
}

fn set_i64_in(value: &mut Value, key: &str, next: i64) {
    if let Some(map) = value.as_object_mut() {
        map.insert(key.to_string(), json!(next));
    }
}

fn get_i64_in(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}
/// 出战编队干员实例 id（请求 shape：`{ slots: [{ charInstId }] }`）。
/// 实时结算与 WAL 重放共用有序去重，历史重复槽位也只能累计一次信赖。
fn squad_inst_ids(squad: &Value) -> Vec<i64> {
    let Some(slots) = squad.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| slot.get("charInstId").and_then(Value::as_i64))
        .filter(|id| *id > 0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn apply_deepsea_favor(state: &mut PlayerState, squad: &Value, group: &str, gain: i64) {
    if gain <= 0 {
        return;
    }
    for inst in squad_inst_ids(squad) {
        let inst = inst.to_string();
        let points = crate::act17side::battle_favor(state, Some(group), &inst, gain);
        state.add_favor_point(&inst, points);
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_battle_favor(
    state: &mut PlayerState,
    package: Option<&Package>,
    started_at: i64,
    stage: &str,
    squad: &Value,
    gain: i64,
    obsidian_bonus: &[i64],
    boosted_chars: &[&str],
    mainline_bp: Option<&crate::mainline_bp::BattleBonus>,
    main_buff: Option<&crate::mission::main_buff::FavorBonus>,
    mainss_favored: &[&str],
) {
    if gain <= 0 {
        return;
    }
    let has_event_bonus = crate::act11d0::stage_belongs(stage)
        || crate::act19side::stage_belongs(stage)
        || act20side::stage_belongs(stage)
        || crate::act21side::stage_belongs(stage)
        || crate::interlock::stage_belongs(stage)
        || crate::act25side::content::stage_belongs(stage)
        || crate::act29side::stage_belongs(stage)
        || act32side::stage_belongs(stage)
        || crate::act36side::is_stage(stage)
        || crate::act38side::stage_belongs(stage)
        || crate::act42side::stage_belongs(stage)
        || crate::act44side::stage_belongs(stage)
        || crate::act45side::stage_belongs(stage)
        || crate::arkodc::stage_belongs(stage)
        || snow_mountain::stage_belongs(stage)
        || crate::act54side::stage_belongs(stage)
        || crate::act55side::stage_belongs(stage);
    for inst in squad_inst_ids(squad) {
        let mut points = gain as f64;
        if obsidian_bonus.contains(&inst) {
            points *= 1.5;
        }
        let inst = inst.to_string();
        if let Some(package) = package.filter(|_| has_event_bonus) {
            if let Some(char_id) = state.get_str(&["troop", "chars", &inst, "charId"]) {
                if crate::act11d0::stage_belongs(stage) {
                    points = crate::act11d0::favor_gain(package, stage, started_at, &char_id, gain);
                } else if crate::act21side::stage_belongs(stage) {
                    points = crate::act21side::economy::favor_gain(package, stage, started_at, &char_id, gain);
                } else if crate::act25side::content::stage_belongs(stage)
                    || crate::act45side::stage_belongs(stage)
                {
                    let bonus = if crate::act45side::stage_belongs(stage) {
                        crate::act45side::favor_bonus(package, started_at, &char_id)
                    } else {
                        crate::act25side::content::favor_bonus(package, started_at, &char_id)
                    };
                    if bonus {
                        points *= 1.5;
                    }
                } else if crate::act42side::stage_belongs(stage) {
                    if crate::act42side::economy::favor_bonus(package, started_at, &char_id) {
                        points *= 1.5;
                    }
                } else if cart::favor_bonus(package, stage, started_at, &char_id)
                    || crate::act29side::favor_bonus(package, stage, started_at, &char_id)
                    || crate::act19side::favor_bonus(package, stage, started_at, &char_id)
                    || crate::interlock::favor_bonus(package, stage, started_at, &char_id)
                    || crystal_arrow::favor_bonus(package, stage, started_at, &char_id)
                    || crate::act36side::favor_bonus(package, stage, started_at, &char_id)
                    || crate::act38side::favor_bonus(package, stage, started_at, &char_id)
                    || crate::act44side::favor_bonus(package, stage, started_at, &char_id)
                    || crate::arkodc::favor_bonus(package, stage, started_at, &char_id)
                    || snow_mountain::favor_bonus(package, stage, started_at, &char_id)
                    || (crate::act54side::stage_belongs(stage)
                        && crate::act54side::favor_bonus(package, stage, started_at, &char_id))
                    || crate::act55side::favor_bonus(package, stage, started_at, &char_id)
                {
                    points *= 1.5;
                }
            }
        }
        if !boosted_chars.is_empty()
            && state
                .get_str(&["troop", "chars", &inst, "charId"])
                .is_some_and(|id| boosted_chars.contains(&id.as_str()))
        {
            points *= 1.5;
        }
        if !mainss_favored.is_empty()
            && state.get_str(&["troop", "chars", &inst, "charId"])
                .is_some_and(|id| mainss_favored.contains(&id.as_str()))
        {
            points *= 1.5;
        }
        if mainline_bp.is_some() || main_buff.is_some() {
            if let Some(char_id) = state.get_str(&["troop", "chars", &inst, "charId"]) {
                let percent = mainline_bp.map_or(0, |bonus| bonus.favor_percent(&char_id))
                    + main_buff.map_or(0, |bonus| bonus.percent(&char_id));
                points *= 1.0 + percent as f64 / 100.0;
            }
        }
        state.add_favor_point(&inst, points);
    }
}

/// 本次行动使用的六星词条：优先读开战凭证（客户端 `extra.sixStar.tags`），
/// 旧日志没有该字段时回退到存档 `tagSelected`。
fn six_star_selected_tags(state: &mut PlayerState, pending: &Value, stage_id: &str) -> Vec<String> {
    if let Some(value) = pending.get("sixStarTags") {
        return value
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
    }
    state
        .get(&[DUNGEON, "sixStar", "stages", stage_id, "tagSelected"])
        .and_then(|value| value.as_array().cloned())
        .map(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 普通战斗沿用客户端 SquadModel/RequestSquadSlot 形状；预设编队关卡允许省略编队。
/// null 槽保留位置，显式提供的干员必须属于玩家且不重复，避免重复累计出战信赖。
fn standard_squad_valid(state: &mut PlayerState, squad: &Value, predefined: bool) -> bool {
    if squad.is_null() {
        return predefined;
    }
    let Some(model) = squad.as_object() else {
        return false;
    };
    for field in ["squadId", "name"] {
        if model
            .get(field)
            .is_some_and(|value| !value.is_null() && !value.is_string())
        {
            return false;
        }
    }
    let slots = match model.get("slots") {
        None | Some(Value::Null) => return predefined,
        Some(slots) => slots,
    };
    let Some(items) = slots.as_array() else {
        return false;
    };
    if items.len() > 12 {
        return false;
    }
    let Ok(slots) = crate::quest::parse_slots(slots) else {
        return false;
    };
    let mut instances = BTreeSet::new();
    for slot in slots.into_iter().flatten() {
        let inst = slot.char_inst_id;
        if inst <= 0
            || !instances.insert(inst)
            || state
                .get(&["troop", "chars", &inst.to_string()])
                .is_none()
        {
            return false;
        }
    }
    predefined || !instances.is_empty()
}

// ---------------------------------------------------------------------------
// 静态表读取
// ---------------------------------------------------------------------------

/// 从内容包解析一关的配置（关卡不在 StageTable → None）。
pub fn resolve_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    resolve_stage_record(
        package, stage_id, package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id), None,
    )
}

pub(crate) fn resolve_stage_at(package: &Package, stage_id: &str, now: i64) -> Option<StandardBattleStage> {
    let mut stage = resolve_stage_record(package, stage_id, stage_record_at(package, stage_id, now), Some(now))?;
    if let Some(zone) = crate::default_activity::limited_zone(package, stage_id, now)
        .map(str::to_owned)
        .or_else(|| crate::act9d0::limited_zone(package, stage_id, now))
    {
        stage.zone_id = zone;
    }
    crate::act25side::content::stage_variant(package, now, &mut stage);
    volcano::apply_original_challenge(package, now, &mut stage);
    crate::act38side::stage_variant(package, now, &mut stage);
    crate::act42side::economy::stage_variant(package, now, &mut stage);
    crate::act44side::stage_variant(package, now, &mut stage);
    snow_mountain::stage_variant(package, now, &mut stage);
    Some(stage)
}

pub(crate) fn stage_record_at<'a>(package: &'a Package, stage_id: &str, now: i64) -> Option<dtnext_data::Record<'a>> {
    if crate::mainss::is_permanent_stage(package, stage_id, now)
        || crate::act9d0::retro_stage(package, stage_id, now)
        || crate::act11d0::retro_stage(package, stage_id, now)
        || crate::act13d5::retro_stage(package, stage_id, now)
        || crate::act5d0::retro_stage(package, stage_id, now)
        || act20side::retro_stage(package, stage_id, now)
        || crate::act19side::retro_stage(package, stage_id, now)
        || crate::act21side::retro_stage(package, stage_id, now)
        || crate::act25side::content::retro_stage(package, stage_id, now)
        || volcano::retro_stage(package, stage_id, now)
        || crate::act29side::retro_stage(package, stage_id, now)
        || crate::act38side::retro_stage(package, stage_id, now)
        || crate::act42side::economy::retro_stage(package, stage_id, now)
        || crate::act44side::retro_stage(package, stage_id, now)
        || snow_mountain::retro_stage(package, stage_id, now)
    {
        package.record("retro_table", "StageList", stage_id)
    } else {
        package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
    }
}

fn resolve_stage_record(
    package: &Package,
    stage_id: &str,
    record: Option<Record<'_>>,
    now: Option<i64>,
) -> Option<StandardBattleStage> {
    let Some(record) = record else {
        // 悖论模拟（干员密录 mem_ 关卡）：不进 StageTable，按 handbook 元数据构造
        // 零理智/零经验/零金币、无前置、无掉落的可结算关卡片段。
        let meta = paradox_meta(package, stage_id)?;
        return Some(StandardBattleStage {
            stage_id: meta.stage_id,
            zone_id: meta.zone_id,
            ap_cost: 0,
            ap_fail_return: 0,
            exp_gain: 0,
            gold_gain: 0,
            pass_favor: 0,
            complete_favor: 0,
            practice_ticket_cost: 0,
            danger_level: String::new(),
            first_rewards: Vec::new(),
            drop_entries: Vec::new(),
            unlock_conditions: Vec::new(),
        });
    };
    Some(stage_from_record(package, stage_id, &record, now))
}

fn stage_from_record(
    package: &Package,
    stage_id: &str,
    record: &Record<'_>,
    now: Option<i64>,
) -> StandardBattleStage {
    let stage_id = record.str("StageId").unwrap_or(stage_id).to_string();
    let zone_id = record.str("ZoneId").unwrap_or("").to_string();
    let ap_cost = record.i64("ApCost").unwrap_or(0).max(0);
    let ap_fail_return = record.i64("ApFailReturn").unwrap_or(ap_cost).max(0);
    let exp_gain = record.i64("ExpGain").unwrap_or(0).max(0);
    let gold_gain = record.i64("GoldGain").unwrap_or(0).max(0);
    let pass_favor = record.i64("PassFavor").unwrap_or(ap_cost).max(0);
    let complete_favor = record.i64("CompleteFavor").unwrap_or(ap_cost).max(0);
    let practice_ticket_cost = record.i64("PracticeTicketCost").unwrap_or(1).max(0);
    let danger_level = record.str("DangerLevel").unwrap_or("").to_string();
    let mut first_rewards = Vec::new();
    let mut drop_entries = Vec::new();
    let archived_rewards = if crate::act12side::is_stage(&stage_id)
        && now.is_some_and(|now| crate::act12side::archived(package, now))
    {
        package.record("retro_table", "StageList", &stage_id)
    } else {
        None
    };
    let reward_record = archived_rewards.as_ref().unwrap_or(record);
    let timely_drops = now
        .filter(|_| zone_id == year5::ZONE_ID)
        .and_then(|now| year5::stages::temporary_drops(package, &stage_id, now));
    if let Some(drop_info) = timely_drops.or_else(|| reward_record.table("StageDropInfo")) {
        if let Some(list) = drop_info.list("DisplayDetailRewards") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let drop_type = entry.i64("DropType").unwrap_or(0);
                let item_id = entry.str("Id").unwrap_or("").to_string();
                if item_id.is_empty() || (timely_drops.is_some() && item_id == year5::COIN_ID) {
                    continue;
                }
                let item_type = item_type_name(package, entry.i64("Type").unwrap_or(0));
                if FIRST_CLEAR_DROP_TYPES.contains(&drop_type) {
                    first_rewards.push(RewardBundle::new(item_id, 1, item_type));
                    continue;
                }
                if matches!(drop_type, 2 | 3 | 4) {
                    drop_entries.push(StageDropEntry {
                        drop_type,
                        // FlatBuffers 省略默认枚举值 0 ⇒ 字段缺失即 ALWAYS。
                        occ_percent: entry.i64("OccPercent").unwrap_or(0),
                        item_id,
                        item_type,
                    });
                }
            }
        }
    }
    let mut unlock_conditions = Vec::new();
    if let Some(list) = record.list("UnlockCondition") {
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            let Some(condition_stage) = entry.str("StageId") else {
                continue;
            };
            if condition_stage.trim().is_empty()
                || (zone_id == year5::ZONE_ID
                    && now.is_some_and(|now| year5::lift_prerequisite(package, now, condition_stage)))
            {
                continue;
            }
            let Some(need) = required_state(package, entry.i64("CompleteState").unwrap_or(0))
            else {
                continue;
            };
            unlock_conditions.push((condition_stage.to_string(), need));
        }
    }
    StandardBattleStage {
        stage_id,
        zone_id,
        ap_cost,
        ap_fail_return,
        exp_gain,
        gold_gain,
        pass_favor,
        complete_favor,
        practice_ticket_cost,
        danger_level,
        first_rewards,
        drop_entries,
        unlock_conditions,
    }
}

fn resolve_obsidian_stage(
    package: &Package,
    stage_id: &str,
    edition: ObsidianEdition,
    now: i64,
) -> Option<(StandardBattleStage, ObsidianBattleEntry)> {
    let record = obsidian::stage_record(package, stage_id, edition)?;
    let mut stage = stage_from_record(package, stage_id, &record, Some(now));
    let entry = obsidian::configure(&mut stage, &record, edition, now);
    Some((stage, entry))
}

pub(crate) fn resolve_player_stage_at(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Option<(StandardBattleStage, Option<ObsidianBattleEntry>)> {
    if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
        if !obsidian::available(state, package, now, stage_id, edition) {
            return None;
        }
        let (stage, entry) = resolve_obsidian_stage(package, stage_id, edition, now)?;
        return Some((stage, Some(entry)));
    }
    if crate::vec_break::stage_belongs(package, stage_id)
        || crate::boss_rush::stage_belongs(package, stage_id)
        || crate::act_dp::stage_belongs(package, stage_id)
        || crate::football::stage_belongs(package, stage_id)
        || crate::multiplay_verify2::stage_belongs(package, stage_id)
        || crate::halfidle::stage_belongs(stage_id)
        || crate::act42d0::stage_belongs(package, stage_id)
        || (crate::interlock::stage_belongs(stage_id)
            && !crate::interlock::training_open(state, package, stage_id, now))
    {
        return None;
    }
    let stage = resolve_stage_at(package, stage_id, now)?;
    if stage_not_open_yet(package, &stage.stage_id, now)
        || (stage.zone_id == year5::ZONE_ID && !year5::chapter_ready(state, package, now))
        || !crate::mainss::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act9d0::player_stage_open(state, package, &stage.stage_id, now)
        || (stage.stage_id == crate::fifth_anniv::EG6 && !crate::fifth_anniv::hidden_story_open(state))
        || (act32side::stage_belongs(&stage.stage_id) && !act32side::unlocked(state))
        || !crate::act11d0::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act13d5::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act5d0::player_stage_open(state, package, &stage.stage_id, now)
        || (crate::act36side::is_stage(&stage.stage_id) && !crate::act36side::entered(state))
        || !crate::act12side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_item_unlocked(state, package, &stage.stage_id)
        || !crate::act19side::player_stage_open(state, package, &stage.stage_id, now)
        || !act20side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act21side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act25side::content::player_stage_open(state, package, &stage.stage_id, now)
        || !volcano::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act29side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act38side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act42side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act44side::player_stage_open(state, package, &stage.stage_id, now)
        || (crate::arkodc::stage_belongs(&stage.stage_id)
            && (!crate::arkodc::standard_stage(&stage.stage_id) || !crate::arkodc::entered(state)))
        || !snow_mountain::player_stage_open(state, package, &stage.stage_id, now)
        || (crate::act54side::stage_belongs(&stage.stage_id) && !crate::act54side::entered(state))
        || (crate::story_collection::stage_belongs(package, &stage.stage_id)
            && !crate::story_collection::entered(state))
        || (crate::act55side::stage_belongs(&stage.stage_id) && !crate::act55side::entered(state))
    {
        return None;
    }
    Some((stage, None))
}

/// 解锁条件 → 前置关卡存档 state 下限。
///
/// 枚举 `PlayerBattleRank` = FAIL(1)/PASS(2)/COMPLETE(3)，与关卡 state 同尺度
/// （1 = 失败过、2 = 二星通关、3 = 三星通关）⇒ 下限就是枚举值本身。PRTS 佐证：1-2 的
/// 解锁条件写作「2星通关 1-1」，对应数据里前置条件 PASS(2)。参考实现 requiredStateOf
/// 把 PASS→1、COMPLETE→2 是错的（它用官服满配存档「1662/1662 零违约」反推，但满配存档
/// 的前置关卡 state 全是 3，任何 ≤3 的映射都零违约，验证不具备区分度）；FAIL/ERR_ZERO
/// 不参与判定，宁放过不误伤。
fn required_state(package: &Package, complete_state: i64) -> Option<i64> {
    match package.enum_name(UNLOCK_RANK_ENUM, complete_state) {
        Some("PASS") | Some("COMPLETE") => Some(complete_state),
        Some(_) => None,
        None => (complete_state > 0).then_some(complete_state),
    }
}

/// 剧情结算与战斗开局共用前置条件，避免剧情入口绕过同一条解锁链。
pub(crate) fn stage_conditions_satisfied(
    state: &mut PlayerState,
    conditions: &[(String, i64)],
) -> bool {
    conditions.iter().all(|(stage_id, need)| {
        *need <= 0
            || state
                .get_i64(&[DUNGEON, "stages", stage_id, "state"])
                .unwrap_or(0)
                >= *need
    })
}

/// 关卡开局条件（stage_table.StageStartConds 的一条）。
///
/// 数据形状：requireChars:[{charId,evolvePhase}]、excludeAssists:[charId]、isNotPass，
/// 例如 8-16 / 14-19 要求编队里带「精英二阿米娅」。excludeAssists 由「编队槽位只引用本玩家
/// troop.chars 实例」（助战走 assistFriend 独立字段）天然满足。isNotPass 按「仅在关卡未通关时
/// 校验」理解（本数据里 4 条全为 true；未在真机验证，但要求的干员是精英化不可逆的阿米娅，
/// 已通关存档必然仍满足，对官服行为零差异）。
#[derive(Debug, Clone, Default)]
struct StageStartCond {
    require_chars: Vec<(String, i64)>,
    is_not_pass: bool,
}

/// 读一关的开局条件；无 requireChars 返回 None。
fn stage_start_cond(package: &Package, stage_id: &str) -> Option<StageStartCond> {
    let record = package.record(STAGE_TABLE, STAGE_START_CONDS_CONTAINER, stage_id)?;
    let mut require_chars = Vec::new();
    if let Some(list) = record.list("RequireChars") {
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            let Some(char_id) = entry.str("CharId") else {
                continue;
            };
            if char_id.trim().is_empty() {
                continue;
            }
            let phase = entry.i64("EvolvePhase").unwrap_or(0).max(0);
            require_chars.push((char_id.to_string(), phase));
        }
    }
    if require_chars.is_empty() {
        return None;
    }
    Some(StageStartCond {
        require_chars,
        is_not_pass: record.bool("IsNotPass").unwrap_or(false),
    })
}

/// 编队槽位 → (charId, evolvePhase, level)；槽位为空或 charInstId 不在 troop.chars 时跳过。
///
/// 客户端 wire 是 squad: {slots: [{charInstId, ...} | null]}（battleStart 请求体）。
pub(crate) fn squad_char_stats(state: &mut PlayerState, squad: &Value) -> Vec<(String, i64, i64)> {
    let Some(slots) = squad.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for slot in slots {
        let Some(inst) = slot.get("charInstId").and_then(Value::as_i64) else {
            continue;
        };
        let key = inst.to_string();
        let Some(entry) = state.get(&["troop", "chars", key.as_str()]) else {
            continue;
        };
        let Some(char_id) = entry.get("charId").and_then(Value::as_str) else {
            continue;
        };
        let phase = entry
            .get("evolvePhase")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let level = entry.get("level").and_then(Value::as_i64).unwrap_or(0);
        out.push((char_id.to_string(), phase, level));
    }
    out
}

/// 关卡是否「尚未开放」：开放窗口整段仍在未来（StartTs > now，且 EndTs 也 > now 或缺失）。
///
/// 数据形状实测（内容包 2.7.71）：2701 条窗口，如 `main_17-01` = [1777590000, 1778788799]
/// （2026-05 才开放）、`act55side_09` = [1793487600, 1795291199]（2026-11 才开放）、
/// `hard_16-01` = [1760601600, 1761163199]（2025-10-16 才开放，突袭关晚主线一周）；
/// 957 关无窗口（主线老关 / 剿灭 camp_* / 资源关 / 悖论模拟 mem_ 等常驻内容）。
/// 48 条 EndTs<=0 视为「开放后常驻」。
pub fn stage_not_open_yet(package: &Package, stage_id: &str, now: i64) -> bool {
    if let Some(open) = crate::mainss::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::april_fool::rap_stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::arkodc::stage_belongs(stage_id) {
        return !crate::arkodc::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::story_collection::stage_gate(package, stage_id, now) {
        return !open;
    }
    if crate::act55side::stage_belongs(stage_id) {
        return !crate::act55side::stage_open(package, stage_id, now);
    }
    if crate::act54side::stage_belongs(stage_id) {
        return !crate::act54side::stage_open(package, stage_id, now);
    }
    if act32side::stage_belongs(stage_id) {
        return !crystal_arrow::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act38side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act42side::economy::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act45side::stage_belongs(stage_id) {
        return !crate::act45side::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act25side::content::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = volcano::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act36side::is_stage(stage_id) {
        return !crate::act36side::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act24side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act21side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act19side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act11d0::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act5d0::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act12side::is_stage(stage_id) && crate::act12side::active_id(package, now).is_some() {
        return false;
    }
    if let Some(open) = crate::act13d5::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act13side::zone_open(package, now, stage_id) {
        return !open;
    }
    if let Some(open) = act20side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act29side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act44side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = snow_mountain::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::default_activity::stage_open(package, stage_id, now)
        .or_else(|| crate::act9d0::stage_open(package, stage_id, now))
    {
        return !open;
    }
    if crate::default_activity::stage_belongs(stage_id) {
        return true;
    }
    let Some(record) = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id) else {
        return false;
    };
    let start = record.i64("StartTs").unwrap_or(0);
    let end = record.i64("EndTs").unwrap_or(0);
    if start <= 0 || now >= start {
        return false;
    }
    end <= 0 || now < end
}

/// 区域表是否处在再战激励时间窗口，具体的扣费和返还由开战规则处理。
fn ap_protect_period(package: &Package, zone_id: &str, now: i64) -> bool {
    if zone_id.trim().is_empty() {
        return false;
    }
    let Some(record) = package.record(STAGE_TABLE, AP_PROTECT_ZONE_CONTAINER, zone_id) else {
        return false;
    };
    let Some(list) = record.list("TimeRanges") else {
        return false;
    };
    (0..list.len())
        .filter_map(|index| list.table(index))
        .any(|entry| {
            let start = entry.i64("StartTs").unwrap_or(0);
            let end = entry.i64("EndTs").unwrap_or(0);
            start > 0 && end > 0 && now >= start && now <= end
        })
}

/// "精英2 LV.30" → 30（取末尾两位数字，与客户端/参考实现同口径）。
fn danger_level_number(danger: &str) -> Option<i64> {
    let tail: String = danger.chars().rev().take(2).collect();
    let digits: String = tail.chars().rev().collect::<String>().replace('.', "");
    digits.parse::<i64>().ok()
}

/// 战力不足提示：DangerLevel 要求「精英1/精英2 + 等级」，编队任一干员不满足就置
/// notifyPowerScoreNotEnoughIfFailed（只提示，不拒绝开战；参考实现同口径）。
fn power_score_not_enough(
    state: &mut PlayerState,
    stage: &StandardBattleStage,
    squad: &Value,
) -> bool {
    let danger = stage.danger_level.trim();
    if danger.is_empty() || danger == "-" {
        return false;
    }
    let required_phase = if danger.starts_with("精英2") {
        2
    } else if danger.starts_with("精英1") {
        1
    } else {
        return false;
    };
    let Some(stage_level) = danger_level_number(danger) else {
        return false;
    };
    squad_char_stats(state, squad)
        .iter()
        .any(|(_, phase, level)| *phase < required_phase || *level < stage_level)
}
/// 解锁链静态索引（按内容包缓存；一个进程只服务一个内容包，内容包热替换时按指针重建）。
struct UnlockIndex {
    /// 关卡表顺序的关卡 id。
    ids: Vec<String>,
    /// 每关的解锁前置（空 = 无条件关卡）；已按 required_state 换算成 state 下限。
    conditions: Vec<Vec<(String, i64)>>,
    /// 前置关卡 id → 依赖它的关卡下标（表序）。
    dependents: HashMap<String, Vec<usize>>,
    /// 仅官方给定正 SlProgress 的关卡参与主线排序；零值不推测为某个普通难度节点。
    progress_by_stage: HashMap<String, i64>,
    /// 同一序号可能有多条记录，必须保留歧义而不能按字典遍历顺序选一条。
    stages_by_progress: HashMap<i64, Vec<usize>>,
}

static UNLOCK_INDEX: Mutex<Option<(usize, Arc<UnlockIndex>)>> = Mutex::new(None);

/// 取（或构建）解锁链静态索引：建一次约 18ms，之后每次结算只判定候选关卡。
fn unlock_index(package: &Package) -> Arc<UnlockIndex> {
    let key = package as *const Package as usize;
    if let Ok(guard) = UNLOCK_INDEX.lock() {
        if let Some((cached, index)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(index);
            }
        }
    }
    let index = Arc::new(build_unlock_index(package));
    if let Ok(mut guard) = UNLOCK_INDEX.lock() {
        *guard = Some((key, Arc::clone(&index)));
    }
    index
}

fn build_unlock_index(package: &Package) -> UnlockIndex {
    let mut index = UnlockIndex {
        ids: Vec::new(),
        conditions: Vec::new(),
        dependents: HashMap::new(),
        progress_by_stage: HashMap::new(),
        stages_by_progress: HashMap::new(),
    };
    let Some(keys) = package.keys(STAGE_TABLE, STAGES_CONTAINER) else {
        return index;
    };
    for key in keys {
        let mut conditions = Vec::new();
        let mut progress = 0;
        if let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, &key) {
            progress = record.i64("SlProgress").unwrap_or(0);
            if let Some(list) = record.list("UnlockCondition") {
                for position in 0..list.len() {
                    let Some(entry) = list.table(position) else {
                        continue;
                    };
                    let Some(prerequisite) = entry.str("StageId") else {
                        continue;
                    };
                    let prerequisite = prerequisite.trim();
                    if prerequisite.is_empty() {
                        continue;
                    }
                    let Some(need) =
                        required_state(package, entry.i64("CompleteState").unwrap_or(0))
                    else {
                        continue;
                    };
                    conditions.push((prerequisite.to_string(), need));
                }
            }
        }
        let position = index.ids.len();
        if progress > 0 {
            index.progress_by_stage.insert(key.clone(), progress);
            index
                .stages_by_progress
                .entry(progress)
                .or_default()
                .push(position);
        }
        for (prerequisite, _) in &conditions {
            index
                .dependents
                .entry(prerequisite.clone())
                .or_default()
                .push(position);
        }
        index.ids.push(key);
        index.conditions.push(conditions);
    }
    index
}

/// 在真实通关状态写入后推进主线推荐指针；与关卡补建分开，避免「下关已存在」或
/// 「本关没有 UnlockCondition 反向边」阻断指针推进。训练/剧情也按正 SlProgress 参与。
///
/// 只采用官方连续序号 r+1 的唯一候选：缺号不跨越、重复不猜选；未知旧指针与更靠后的
/// 已有指针原样保留。候选还必须满足前置和开放窗口，零序号难度分支不映射到普通关。
pub(crate) fn advance_main_stage_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<bool, RuleError> {
    if state
        .get_i64(&[DUNGEON, "stages", stage_id, "state"])
        .unwrap_or(0)
        < 2
    {
        return Ok(false);
    }
    if year5::chapter_stage(package, stage_id)
        && year5::active(package, now)
        && state
            .get_i64(&[DUNGEON, "stages", year5::PERMANENT_ENTRY, "state"])
            .unwrap_or(0) < 2
    {
        return Ok(false);
    }
    let index = unlock_index(package);
    let Some(&progress) = index.progress_by_stage.get(stage_id) else {
        return Ok(false);
    };
    let current = match state.get(&["status", "mainStageProgress"]) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(current)) => current,
        _ => return Ok(false),
    };
    if !current.is_empty() {
        match index.progress_by_stage.get(&current) {
            Some(&known) if known <= progress => {}
            _ => return Ok(false),
        }
    }
    let Some(next_progress) = progress.checked_add(1) else {
        return Ok(false);
    };
    let Some(candidates) = index.stages_by_progress.get(&next_progress) else {
        return Ok(false);
    };
    if candidates.len() != 1 {
        return Ok(false);
    }
    let position = candidates[0];
    let next_stage = &index.ids[position];
    let mut conditions = index.conditions[position].as_slice();
    let chapter_stage;
    if year5::chapter_stage(package, next_stage) {
        if !year5::chapter_ready(state, package, now) {
            return Ok(false);
        }
        let Some(stage) = resolve_stage_at(package, next_stage, now) else {
            return Ok(false);
        };
        chapter_stage = stage;
        conditions = &chapter_stage.unlock_conditions;
    }
    if !stage_conditions_satisfied(state, conditions)
        || stage_not_open_yet(package, next_stage, now)
        || !crate::mainss::player_stage_open(state, package, next_stage, now)
    {
        return Ok(false);
    }
    Ok(state.set_value(
        &["status", "mainStageProgress"],
        Value::String(next_stage.clone()),
    )?)
}

/// 解锁链扫描（参考实现 scanUnlockChain 的 battle 模式）：把「前置条件已满足且尚未入档」
/// 的关卡按表序写入默认状态，返回本次新解锁的关卡 id。
///
/// 与参考实现的有意差异（见 docs/design.md）：
/// - 只从**本次结算关卡的锚点**出发（参考实现还会从整份存档的已入档关卡与「全部无条件
///   关卡」出发）：后者会把 203 个尚未开放的活动玩法关卡一次性灌进存档。官方在活动开放时
///   播种这些关卡，本仓没有活动播种点，故不在这里补；
/// - 条件判定用「存档命中 OR 锚点命中」（参考实现是两项**相加**：同一条件双计会让
///   passCondition 超过条件数而永不解锁，属其遗留 bug）；
/// - `mainStageProgress` 由独立的 advance_main_stage_progress 按官方 SlProgress 推进，
///   不能把任意解锁分支或表的字典顺序当作下一主线关卡；
/// - 新条目 `noCostCnt` 恒 0：真实官服存档里「已解锁未打过」的 276 关中 271 关 noCostCnt=0
///   （其余 5 关是个别活动的特例，无成文规则），DoctoratePy/LocalArknights 的 unlockStage
///   同样写 0；参考实现 DoctorateTs 的 `noCostByMarker` 给普通关写 1 会凭空多出一次免理智。
pub(crate) fn scan_unlock_chain(
    state: &mut PlayerState,
    package: &Package,
    anchor_stage: &str,
    anchor_state: i64,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let index = unlock_index(package);
    let mut unlocked = Vec::new();
    if anchor_state >= 2 && matches!(anchor_stage, year5::LIMITED_ENTRY | year5::PERMANENT_ENTRY) {
        unlocked.extend(year5::open_chapter(state, package, now)?.map(str::to_owned));
    }
    let Some(dependents) = index.dependents.get(anchor_stage) else {
        return Ok(unlocked);
    };
    let mut writes: Vec<(String, Value)> = Vec::new();
    for &position in dependents {
        let stage_id = &index.ids[position];
        if stage_id == crate::fifth_anniv::EG6 && !crate::fifth_anniv::hidden_story_open(state) {
            continue;
        }
        let in_year5_chapter = year5::chapter_stage(package, stage_id);
        if in_year5_chapter
            && (stage_not_open_yet(package, stage_id, now) || !year5::chapter_ready(state, package, now))
        {
            continue;
        }
        if crate::vec_break::stage_belongs(package, stage_id)
            || crate::boss_rush::stage_belongs(package, stage_id)
            || crate::act_dp::stage_belongs(package, stage_id)
            || crate::football::stage_belongs(package, stage_id)
            || crate::halfidle::stage_belongs(stage_id)
            || crate::act42d0::stage_belongs(package, stage_id)
        {
            continue;
        }
        if crate::mainss::stage_open(package, stage_id, now).is_some_and(|open| {
            !open || !crate::mainss::player_stage_open(state, package, stage_id, now)
        }) {
            continue;
        }
        if !crate::act9d0::player_stage_open(state, package, stage_id, now) {
            continue;
        }
        if crate::act13d5::stage_open(package, stage_id, now).is_some_and(|open| {
            !open || !crate::act13d5::player_stage_open(state, package, stage_id, now)
        }) {
            continue;
        }
        if crate::interlock::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
            continue;
        }
        if let Some(open) = crate::story_collection::stage_gate(package, stage_id, now) {
            if !open || !crate::story_collection::entered(state) {
                continue;
            }
        }
        if crate::act36side::is_stage(stage_id)
            && (stage_not_open_yet(package, stage_id, now) || !crate::act36side::entered(state))
        {
            continue;
        }
        if crate::act45side::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
            continue;
        }
        if crate::act12side::manual_fog_stage(package, now, stage_id)
            || (crate::act11d0::stage_belongs(stage_id)
                && (stage_not_open_yet(package, stage_id, now)
                    || !crate::act11d0::player_stage_open(state, package, stage_id, now)))
        {
            continue;
        }
        if let Some(open) = crate::act5d0::stage_open(package, stage_id, now) {
            if !open || !crate::act5d0::player_stage_open(state, package, stage_id, now) {
                continue;
            }
        }
        if act20side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !act20side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act19side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act19side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act21side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act21side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act25side::content::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act25side::content::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if stage_id.starts_with("act50side_")
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act24side::stage_item_unlocked(state, package, stage_id))
        {
            continue;
        }
        if volcano::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !volcano::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act29side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act29side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if act32side::stage_belongs(stage_id)
            && (!crystal_arrow::stage_open(package, stage_id, now) || !act32side::unlocked(state))
        {
            continue;
        }
        if crate::act38side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act38side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act42side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act42side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act44side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act44side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if snow_mountain::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !snow_mountain::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act54side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now) || !crate::act54side::entered(state))
        {
            continue;
        }
        if crate::arkodc::stage_belongs(stage_id)
            && (!crate::arkodc::standard_stage(stage_id) || !crate::arkodc::stage_open(package, stage_id, now))
        {
            continue;
        }
        if state.get(&[DUNGEON, "stages", stage_id.as_str()]).is_some() {
            continue;
        }
        if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
            if !obsidian::available(state, package, now, stage_id, edition) {
                continue;
            }
        }
        let conditions = &index.conditions[position];
        if conditions.is_empty() {
            continue;
        }
        let mut passed = true;
        for (prerequisite, need) in conditions {
            if in_year5_chapter && year5::lift_prerequisite(package, now, prerequisite) {
                continue;
            }
            let saved = state
                .get_i64(&[DUNGEON, "stages", prerequisite.as_str(), "state"])
                .unwrap_or(0);
            let anchor_hit = prerequisite == anchor_stage && anchor_state >= *need;
            if saved < *need && !anchor_hit {
                passed = false;
                break;
            }
        }
        if !passed {
            continue;
        }
        writes.push((
            stage_id.clone(),
            json!({
                "stageId": stage_id,
                "practiceTimes": 0,
                "completeTimes": 0,
                "startTimes": 0,
                "state": 0,
                "hasBattleReplay": 0,
                "noCostCnt": 0,
            }),
        ));
        unlocked.push(stage_id.clone());
    }
    for (stage_id, entry) in writes {
        state.set_value(&[DUNGEON, "stages", stage_id.as_str()], entry)?;
    }
    Ok(unlocked)
}

/// 在 handbook_info_table.HandbookStageData 里按 StageId 反查悖论模拟关卡元数据。
///
/// 容器是 `vec<{Key,Value}>` 字典（Key=charId），316 条；按 StageId 线性扫描即可。
pub fn paradox_meta(package: &Package, stage_id: &str) -> Option<ParadoxMeta> {
    let wanted = stage_id.trim();
    if wanted.is_empty() {
        return None;
    }
    let keys = package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER)?;
    for key in keys {
        let Some(record) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &key) else {
            continue;
        };
        if record.str("StageId") != Some(wanted) {
            continue;
        }
        let mut rewards = Vec::new();
        if let Some(list) = record.list("RewardItem") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let bundle = RewardBundle::new(
                    entry.str("Id").unwrap_or(""),
                    entry.i64("Count").unwrap_or(0),
                    item_type_name(package, entry.i64("Type").unwrap_or(0)),
                );
                if !bundle.id.is_empty() && bundle.count > 0 {
                    rewards.push(bundle);
                }
            }
        }
        // 开战条件：`HandbookStageData.UnlockParam` 里只有 AWAKE 会在开战时校验
        // （精英化阶段 / 等级），其余类型（FAVOR 等）留给密录故事解锁。数据实测 2.7.71
        // 316 关全部恰一条 AWAKE；缺配置时保持 0/0 = 不额外限制（与旧行为一致）。
        let (mut unlock_phase, mut unlock_level) = (0, 0);
        if let Some(params) = record.list("UnlockParam") {
            for index in 0..params.len() {
                let Some(param) = params.table(index) else {
                    continue;
                };
                let unlock_type = package
                    .enum_name(DATA_UNLOCK_TYPE_ENUM, param.i64("UnlockType").unwrap_or(0))
                    .unwrap_or("NONE");
                if unlock_type != "AWAKE" {
                    continue;
                }
                unlock_phase = param
                    .str("UnlockParam1")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                unlock_level = param
                    .str("UnlockParam2")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
            }
        }
        return Some(ParadoxMeta {
            char_id: record.str("CharId").unwrap_or(&key).to_string(),
            stage_id: wanted.to_string(),
            zone_id: record.str("ZoneId").unwrap_or("").to_string(),
            level_id: record.str("LevelId").unwrap_or("").to_string(),
            rewards,
            unlock_phase,
            unlock_level,
            unlock_ts: record.i64("StageGetTime").unwrap_or(0),
        });
    }
    None
}

/// 悖论模拟开战资格：持有该干员实例，且达到手册 AWAKE 条件（精英化阶段 / 等级）。
fn owns_paradox_char(state: &mut PlayerState, meta: &ParadoxMeta) -> bool {
    let Some(chars) = state.get(&["troop", "chars"]) else {
        return false;
    };
    let Some(chars) = chars.as_object() else {
        return false;
    };
    for instance in chars.values() {
        if instance.get("charId").and_then(Value::as_str) != Some(meta.char_id.as_str()) {
            continue;
        }
        let phase = instance
            .get("evolvePhase")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let level = instance.get("level").and_then(Value::as_i64).unwrap_or(0);
        return phase >= meta.unlock_phase && level >= meta.unlock_level;
    }
    false
}

/// 写悖论模拟进度：`troop.addon.<charId>.stage.<stageId>`。
///
/// 字段口径对齐参考实现 settleParadoxStage：首次记录 fts=now，既有条目保留原 fts
/// （真实存档里有 -1 占位值，不能覆盖）；startTimes/completeTimes 各 +1；state 写
/// 本次 completeState；startTime 是官服的「手书解锁标记」，缺省 2。
fn write_paradox_addon(
    state: &mut PlayerState,
    now: i64,
    meta: &ParadoxMeta,
    complete_state: i64,
) -> Result<(Value, bool), RuleError> {
    let path = [
        "troop",
        "addon",
        meta.char_id.as_str(),
        "stage",
        meta.stage_id.as_str(),
    ];
    let prev = state.get(&path);
    let prev = prev.as_ref().and_then(Value::as_object);
    let prev_i64 = |field: &str| {
        prev.and_then(|object| object.get(field))
            .and_then(Value::as_i64)
    };
    let fts = prev_i64("fts").unwrap_or(now);
    let start_times = prev_i64("startTimes").unwrap_or(0) + 1;
    let complete_times = prev_i64("completeTimes").unwrap_or(0) + 1;
    let start_time = prev_i64("startTime").unwrap_or(2);
    let value = json!({
        "fts": fts,
        "rts": now,
        "startTimes": start_times,
        "completeTimes": complete_times,
        "state": complete_state,
        "startTime": start_time,
    });
    state.set_value(&path, value.clone())?;
    Ok((value, true))
}
/// 玩家等级曲线：PlayerExpMap[i] = 从 Lv(i+1) 升到 Lv(i+2) 所需经验，
/// PlayerApMap[i] = Lv(i+1) 的 maxAp。
fn level_maps(package: &Package) -> (Vec<i64>, Vec<i64>) {
    let Some(root) = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS) else {
        return (Vec::new(), Vec::new());
    };
    let ints = |list: Option<dtnext_data::List<'_>>| -> Vec<i64> {
        list.map(|list| {
            (0..list.len())
                .filter_map(|index| list.i64(index))
                .collect()
        })
        .unwrap_or_default()
    };
    (
        ints(root.list(PLAYER_EXP_MAP)),
        ints(root.list(PLAYER_AP_MAP)),
    )
}

/// 玩家经验入账（含升级与升级补满理智；对齐 kernel/inventory.ts 的 EXP_PLAYER 分支）。
pub(crate) fn grant_player_exp(
    state: &mut PlayerState,
    package: Option<&Package>,
    amount: i64,
) -> Result<(), RuleError> {
    if amount <= 0 {
        return Ok(());
    }
    let (exp_map, ap_map) = package.map(level_maps).unwrap_or_default();
    let mut level = state.get_i64(&["status", "level"]).unwrap_or(1).max(1);
    let mut exp = state
        .get_i64(&["status", "exp"])
        .unwrap_or(0)
        .saturating_add(amount);
    while let Some(need) = exp_map.get(level.saturating_sub(1) as usize) {
        if *need <= 0 || exp < *need {
            break;
        }
        exp -= *need;
        level += 1;
        if let Some(max_ap) = ap_map.get(level.saturating_sub(1) as usize) {
            state.set_i64(&["status", "maxAp"], *max_ap)?;
            state.set_i64(&["status", "ap"], *max_ap)?;
        }
    }
    state.set_i64(&["status", "level"], level)?;
    state.set_i64(&["status", "exp"], exp)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// battleStart
// ---------------------------------------------------------------------------

/// battleStart 落库（battleStart 与 WAL 重放共用）：写关卡 startTimes/practiceTimes、
/// 扣理智或演习券、覆盖战斗凭证。
fn apply_start(
    state: &mut PlayerState,
    writes: &StartWrites<'_>,
    ap_debit: i64,
) -> Result<(), RuleError> {
    if writes.escort_task.is_none() {
        let mut entry = read_stage_entry(state, writes.stage_id);
        let start_times = get_i64_in(&entry, "startTimes") + 1;
        set_i64_in(&mut entry, "startTimes", start_times);
        if writes.is_practice {
            let practice_times = get_i64_in(&entry, "practiceTimes") + 1;
            set_i64_in(&mut entry, "practiceTimes", practice_times);
        }
        write_stage_entry(state, writes.stage_id, &entry)?;
        // /quest/saveBattleReplay 通过最近一次可存录像的战斗反查 stageId。
        ext_set(
            state,
            &["battle", LAST_BATTLE],
            json!({
                "stageId": writes.stage_id,
                "battleId": writes.battle_id,
                "ts": writes.ts,
            }),
        )?;
    }
    write_pending_battle(
        state,
        &json!({
            "entry": "standard",
            "stageId": writes.stage_id,
            "battleId": writes.battle_id,
            "isPractice": writes.is_practice,
            "apCharged": writes.ap_charged,
            "apFailReturn": writes.ap_fail_return,
            "practiceCost": writes.practice_cost,
            "loginTime": writes.login_time,
            "squad": writes.squad,
            "assistFriend": writes.assist_friend,
            "isReplay": if writes.is_replay { 1 } else { 0 },
            "ts": writes.ts,
            "settled": 0,
        }),
    )?;
    if let Some(task) = writes.escort_task {
        ext_set(state, &["battle", PENDING_BATTLE, "escortTask"], json!(task))?;
    }
    if let Some(entry) = writes.obsidian_entry {
        ext_set(state, &["battle", PENDING_BATTLE, "obsidian"], json!(entry))?;
        obsidian::pay(state, &entry)?;
    }
    if writes.is_practice {
        if writes.practice_cost > 0 {
            let current = state
                .get_i64(&["status", "practiceTicket"])
                .unwrap_or(0)
                .max(0);
            state.set_i64(
                &["status", "practiceTicket"],
                (current - writes.practice_cost).max(0),
            )?;
        }
    } else if ap_debit > 0 {
        let current = state.get_i64(&["status", "ap"]).unwrap_or(0).max(0);
        state.set_i64(&["status", "ap"], (current - ap_debit).max(0))?;
    }
    Ok(())
}

/// battleStart 选项（各玩法入口共用的开战参数）。
#[derive(Debug, Clone, Default)]
pub struct BattleStartOptions<'a> {
    pub use_practice_ticket: bool,
    /// 助战干员的形态 ID（无助战时为 None）。
    pub assist_friend: Option<&'a str>,
    /// 是否代理作战（客户端 isReplay）。
    pub is_replay: bool,
    pub is_retro: bool,
}

/// 悖论开战的 outcome 与落档标记。
#[derive(Debug, Clone, Default)]
pub struct MiniBattleStart {
    pub outcome: StandardBattleStartOutcome,
    pub wrote: bool,
}

/// 悖论入口只接受请求干员对应的手册关卡，不能退化为普通关卡或无凭证成功响应。
pub fn paradox_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_id: &str,
    stage_id: Option<&str>,
    squad: &Value,
    battle_id: &str,
) -> Result<MiniBattleStart, RuleError> {
    let rejected = || MiniBattleStart {
        outcome: StandardBattleStartOutcome {
            result: 1,
            ..Default::default()
        },
        wrote: false,
    };
    let Some(package) = package else {
        return Ok(rejected());
    };
    let stage_id = stage_id.unwrap_or("");
    let Some(meta) = paradox_meta(package, stage_id) else {
        return Ok(rejected());
    };
    if meta.char_id != char_id {
        return Ok(rejected());
    }
    let outcome = battle_start_checked(
        state,
        Some(package),
        now,
        stage_id,
        true,
        &BattleStartOptions::default(),
        squad,
        battle_id,
        None,
        ApMode::Standard,
    )?;
    Ok(MiniBattleStart {
        wrote: outcome.result == 0,
        outcome,
    })
}

/// 悖论结算不能消费普通关卡的开战凭证。
pub fn paradox_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    let stage = ext_get(state, &["battle", PENDING_BATTLE]).and_then(|p| {
        p.get("stageId").and_then(Value::as_str).map(str::to_owned)
    });
    if !stage
        .as_deref()
        .is_some_and(|id| package.and_then(|p| paradox_meta(p, id)).is_some())
    {
        return Ok(StandardBattleFinishOutcome {
            result: 1,
            ..Default::default()
        });
    }
    battle_finish(state, package, now, data)
}

/// 标准关卡入口；剿灭必须通过专用入口保存当期开战规则。
pub fn battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> Result<StandardBattleStartOutcome, RuleError> {
    quest_start(state, package, now, stage_id, options, squad, battle_id, ApMode::Standard)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApMode {
    Standard,
    Sequential,
    Multiple,
}

#[allow(clippy::too_many_arguments)]
fn quest_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    ap_mode: ApMode,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let rejected = || StandardBattleStartOutcome {
        result: 1,
        ..Default::default()
    };
    if options.is_replay && load_battle_replay(state, stage_id.trim()).is_empty() {
        return Ok(rejected());
    }
    if let Some(package) = package {
        if let Some(stage) = resolve_stage_at(package, stage_id.trim(), now) {
            if stage.is_campaign() {
                return Ok(rejected());
            }
            let record = if options.is_retro && crate::act9d0::uses_shared_stages(package, &stage.stage_id) {
                package.record("retro_table", "StageList", &stage.stage_id)
            } else {
                stage_record_at(package, &stage.stage_id, now)
            };
            if let Some(record) = record {
                // 剧情关走独立结算；能否演习/代理由能力字段决定，不能从费用为零推断。
                if record.bool("IsStoryOnly") == Some(true)
                    || (options.use_practice_ticket && record.bool("CanPractice") != Some(true))
                    || (options.is_replay && record.bool("CanBattleReplay") != Some(true))
                {
                    return Ok(rejected());
                }
                let predefined = record.bool("IsPredefined") == Some(true)
                    || (!crate::act11d0::stage_belongs(&stage.stage_id)
                        && record.bool("IsHardPredefined") == Some(true));
                if !standard_squad_valid(state, squad, predefined) {
                    return Ok(rejected());
                }
            }
        }
    }
    battle_start_checked(
        state, package, now, stage_id, false, options, squad, battle_id, None, ap_mode,
    )
}

pub(crate) fn start_interlock(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: StandardBattleStage,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let stage_id = stage.stage_id.clone();
    let record = stage_record_at(package, &stage_id, now);
    if (options.use_practice_ticket && record.and_then(|row| row.bool("CanPractice")) != Some(true))
        || (options.is_replay && record.and_then(|row| row.bool("CanBattleReplay")) != Some(true))
    {
        return Ok(StandardBattleStartOutcome { result: 1, ..Default::default() });
    }
    battle_start_checked(
        state, Some(package), now, &stage_id, false, options, squad, battle_id, Some(stage), ApMode::Standard,
    )
}

/// 剿灭入口按内容包开放窗口校验，并将关卡类别固定到凭证，避免跨轮换结算换档。
#[allow(clippy::too_many_arguments)]
pub fn campaign_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let rejected = || StandardBattleStartOutcome { result: 1, ..Default::default() };
    let Some(package) = package else { return Ok(rejected()); };
    let mut draft = state.fork();
    crate::campaign::refresh(&mut draft, package, now)?;
    let kind = match crate::campaign::validate_campaign_stage(&mut draft, package, now, stage_id) {
        Ok(kind) => kind,
        Err(_) => return Ok(rejected()),
    };
    let outcome = battle_start_checked(
        &mut draft, Some(package), now, stage_id, false, options, squad, battle_id, None, ApMode::Standard,
    )?;
    if outcome.result == 0 {
        ext_set(&mut draft, &["battle", PENDING_BATTLE, "campaignKind"], json!(kind.as_i64()))?;
        *state = draft;
    }
    Ok(outcome)
}

/// battleStart 内核：`addon_stage` 标记本次开战是否经干员密录（悖论模拟）入口。
#[allow(clippy::too_many_arguments)]
fn battle_start_checked(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    addon_stage: bool,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    interlock_stage: Option<StandardBattleStage>,
    ap_mode: ApMode,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let use_practice_ticket = options.use_practice_ticket;
    let requested = stage_id.trim();
    let rejected = StandardBattleStartOutcome {
        result: 1,
        battle_id: String::new(),
        ..Default::default()
    };
    if requested.is_empty()
        || (options.is_retro
            && (act32side::stage_belongs(requested)
                || crate::arkodc::stage_belongs(requested)
                || crate::act55side::stage_belongs(requested)))
    {
        return Ok(rejected);
    }
    let Some(package) = package else {
        return Ok(rejected);
    };
    if options.is_retro && snow_mountain::stage_belongs(requested)
        && !snow_mountain::retro_stage(package, requested, now)
    {
        return Ok(rejected);
    }
    let act9d0_retro = crate::act9d0::uses_shared_stages(package, requested)
        && (options.is_retro || crate::act9d0::retro_stage(package, requested, now));
    let resolved = if let Some(stage) = interlock_stage {
        Some((stage, None))
    } else if act9d0_retro {
        crate::act9d0::retro_stage(package, requested, now)
            .then(|| crate::act9d0::retro_id(package, requested, now))
            .flatten()
            .filter(|id| crate::retro::flag(state, &["retro", "block", id, "open"]))
            .and_then(|_| package.record("retro_table", "StageList", requested))
            .map(|row| (stage_from_record(package, requested, &row, Some(now)), None))
    } else if crate::act17side::is_stage(requested) {
        resolve_stage(package, requested).map(|stage| (stage, None))
    } else {
        resolve_player_stage_at(state, package, requested, now)
    };
    let Some((stage, mut obsidian_entry)) = resolved else {
        return Ok(rejected);
    };
    if requested.starts_with("act20side_sp") {
        return Ok(rejected);
    }
    let escort_task = if crate::act21side::escort_stage(package, requested) {
        if use_practice_ticket || options.is_replay {
            return Ok(rejected);
        }
        let Some(task) = crate::act21side::escort_task(state, package, requested, now)? else {
            return Ok(rejected);
        };
        Some(task)
    } else {
        None
    };
    let fixed_wolumonde_squad = matches!(requested, "act11d0_s01#f#" | "act11d0_s02#f#");
    if fixed_wolumonde_squad && options.assist_friend.is_some_and(|id| !id.is_empty()) {
        return Ok(rejected);
    }
    let deepsea = if crate::act17side::is_stage(&stage.stage_id) {
        let Some(group) = crate::act17side::battle_group(
            state, package, now, &stage.stage_id, options.is_retro,
        )? else {
            return Ok(rejected);
        };
        let tech = if options.is_replay {
            ext_get(state, &["battle", "deepSeaReplayTech", &stage.stage_id])
        } else {
            Some(json!(crate::act17side::equipped(state, package, &group)?))
        };
        Some(json!({"group": group, "tech": tech}))
    } else {
        None
    };
    // 悖论模拟（`mem_` 手册关卡）：只能经 /charBuild/addonStage 入口开战，且必须持有该干员并
    // 达到 HandbookStageData.UnlockParam[AWAKE] 的精英化阶段/等级、已过 StageGetTime 开放时间。
    // 修复前任意玩家可对 316 个 mem_ 关卡直接开战，白嫖首通奖励（4003 合成玉等）并写 troop.addon。
    let paradox = paradox_meta(package, &stage.stage_id);
    if addon_stage != paradox.is_some() {
        return Ok(rejected);
    }
    if let Some(meta) = paradox {
        if meta.unlock_ts > 0 && now < meta.unlock_ts {
            return Ok(rejected);
        }
        if !owns_paradox_char(state, &meta) {
            return Ok(rejected);
        }
    }
    // 开放窗口：尚未开放的关卡（未上线的活动关 / 新章节 / 突袭关）拒绝开战。
    // 与 UnlockCondition 拒绝同口径：result=1 空壳、不扣理智、不写凭证。
    if crate::act13side::stage_available(state, package, now, &stage.stage_id) == Some(false)
        || !crate::open_server::v3::resource_zone_available(state, package, &stage.zone_id, now)
    {
        return Ok(rejected);
    }
    // 解锁条件：StageData.UnlockCondition（如 camp_01 需要 main_01-05 通关、main_0x-01 需要前置关 COMPLETE）。
    if !stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Ok(rejected);
    }
    if matches!(requested, "act19side_s01" | "act19side_s02") {
        let allowed = |char_id: &str| crate::act19side::hidden::operator_allowed(requested, char_id);
        if options.assist_friend.is_some_and(|id| !allowed(id))
            || squad_char_stats(state, squad)
                .iter()
                .any(|(id, _, _)| !allowed(id))
        {
            return Ok(rejected);
        }
    }
    // 开局条件（stageStartConds）：如 8-16 / 14-19 要求编队带「精英二阿米娅」。
    // isNotPass=true 表示只在关卡未通关时校验（见 StageStartCond 注释）。
    if let Some(cond) = stage_start_cond(package, &stage.stage_id) {
        let cleared = state
            .get_i64(&[DUNGEON, "stages", stage.stage_id.as_str(), "state"])
            .unwrap_or(0);
        if !(cond.is_not_pass && cleared >= 2) {
            let stats = squad_char_stats(state, squad);
            let satisfied = cond.require_chars.iter().all(|(char_id, need)| {
                stats
                    .iter()
                    .any(|(id, phase, _)| id == char_id && phase >= need)
            });
            if !satisfied {
                return Ok(rejected);
            }
        }
    }
    let practice_cost = stage.practice_ticket_cost.max(0);
    if use_practice_ticket && practice_cost > 0 {
        let held = state.get_i64(&["status", "practiceTicket"]).unwrap_or(0);
        if held < practice_cost {
            return Ok(rejected);
        }
    }
    if let Some(entry) = &mut obsidian_entry {
        if use_practice_ticket {
            entry.ticket_cost = 0;
            entry.ticket_fail_return = 0;
        } else if !obsidian::can_pay(state, entry) {
            return Ok(rejected);
        }
    }
    let entry = read_stage_entry(state, &stage.stage_id);
    let no_cost = get_i64_in(&entry, "noCostCnt") == 1;
    let in_year5_chapter = stage.zone_id == year5::ZONE_ID;
    // EP14 再战激励只在未通关时标记保护，仍在开战时扣除理智。
    let in_ap_protect_period = ap_protect_period(package, &stage.zone_id, now)
        && (!in_year5_chapter || get_i64_in(&entry, "state") < 2);
    let mainss = crate::mainss::is_stage(package, &stage.stage_id);
    let full_first_fail_refund = mainss && in_ap_protect_period
        && get_i64_in(&entry, "state") < 2;
    let ap_protected = no_cost
        || (in_ap_protect_period && !in_year5_chapter && !mainss)
        || stage.ap_cost == 0
        || use_practice_ticket;
    let deferred_ap = ap_mode != ApMode::Standard;
    let ap_charged = if ap_protected && !deferred_ap { 0 } else { stage.ap_cost };
    if ap_charged > 0 {
        let ap = if deferred_ap {
            crate::item::current_ap(state, now)
        } else {
            state.get_i64(&["status", "ap"]).unwrap_or(0)
        };
        if ap < stage.ap_cost {
            return Ok(rejected);
        }
    }
    let mut ap_fail_return = stage.ap_fail_return;
    if no_cost || full_first_fail_refund || (in_year5_chapter && in_ap_protect_period) {
        ap_fail_return = stage.ap_cost;
    } else if in_year5_chapter {
        ap_fail_return = ap_fail_return.min(stage.ap_cost.saturating_sub(1));
    }
    if stage.ap_cost == 0 || use_practice_ticket {
        ap_fail_return = 0;
    }
    // 参考实现口径：免理智 / 保护期置 1，但 0 理智关与演习不标记保护。
    let is_ap_protect =
        if (no_cost || (in_ap_protect_period && !mainss) || full_first_fail_refund)
            && stage.ap_cost > 0 && !use_practice_ticket {
            1
        } else {
            0
        };
    let ap_debit = if ap_mode == ApMode::Multiple {
        ap_fail_return = ap_charged;
        0
    } else if ap_mode == ApMode::Sequential {
        ap_fail_return = if is_ap_protect != 0 {
            ap_charged
        } else {
            ap_fail_return.clamp(0, ap_charged.saturating_sub(1))
        };
        ap_charged - ap_fail_return
    } else {
        ap_charged
    };
    if deferred_ap && !continuous::debit_ap(state, now, ap_debit)? {
        return Ok(rejected);
    }
    let login_time = crate::tower::login_time_of(state);
    apply_start(
        state,
        &StartWrites {
            stage_id: &stage.stage_id,
            battle_id,
            is_practice: use_practice_ticket,
            ap_charged,
            ap_fail_return,
            practice_cost,
            login_time,
            squad: if fixed_wolumonde_squad { &Value::Null } else { squad },
            ts: now,
            assist_friend: options.assist_friend,
            is_replay: options.is_replay,
            obsidian_entry,
            escort_task: escort_task.as_deref(),
        },
        if deferred_ap { 0 } else { ap_debit },
    )?;
    if ap_mode == ApMode::Sequential && no_cost {
        state.set_i64(&[DUNGEON, "stages", &stage.stage_id, "noCostCnt"], 0)?;
        ext_set(state, &["battle", PENDING_BATTLE, "continuousApShield"], json!(true))?;
    }
    if options.is_retro {
        ext_set(state, &["battle", PENDING_BATTLE, "isRetro"], json!(true))?;
    }
    if act9d0_retro {
        ext_set(state, &["battle", PENDING_BATTLE, "act9d0Retro"], json!(true))?;
    }
    if crate::act12side::is_stage(&stage.stage_id) {
        crate::act12side::on_battle_start(state, package, now, &stage.stage_id, use_practice_ticket)?;
        let charms = crate::act12side::battle_charms(
            state, package, now, &stage.stage_id, options.is_replay,
        );
        ext_set(state, &["battle", PENDING_BATTLE, "act12Charms"], json!(charms))?;
    }
    if let Some(deepsea) = deepsea {
        ext_set(state, &["battle", PENDING_BATTLE, "deepSea"], deepsea)?;
    }
    if !use_practice_ticket {
        crate::act25side::prepare_battle(state, package, now, &stage.stage_id)?;
        crate::act42side::prepare_battle(state, package, now, &stage.stage_id)?;
    }
    if act20side::stage_belongs(&stage.stage_id) {
        let parts = cart::configured_parts(state, package, &stage.stage_id, options.is_replay);
        ext_set(state, &["battle", PENDING_BATTLE, "cartParts"], json!(parts))?;
    }
    // 任务事件：消耗理智（CostAp 分支 0，按实扣理智累加）。WAL 重放走 battle_start_replay。
    crate::mission::on_cost_ap(state, package, ap_debit)?;
    Ok(StandardBattleStartOutcome {
        result: 0,
        stage_id: stage.stage_id.clone(),
        battle_id: battle_id.to_string(),
        ap_charged,
        practice_cost,
        login_time,
        ap_fail_return,
        is_ap_protect,
        in_ap_protect_period,
        notify_power_score_not_enough_if_failed: power_score_not_enough(state, &stage, squad),
        obsidian_entry,
    })
}

/// battleStart 的 WAL 重放（不查静态表：判定结果都来自 payload）。
#[allow(clippy::too_many_arguments)]
pub fn battle_start_replay(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    battle_id: &str,
    is_practice: bool,
    ap_charged: i64,
    ap_fail_return: i64,
    practice_cost: i64,
    login_time: i64,
    squad: &Value,
    assist_friend: Option<&str>,
    is_replay: bool,
    obsidian_entry: Option<ObsidianBattleEntry>,
) -> Result<(), RuleError> {
    apply_start(
        state,
        &StartWrites {
            stage_id,
            battle_id,
            is_practice,
            ap_charged,
            ap_fail_return,
            practice_cost,
            login_time,
            squad,
            ts: now,
            assist_friend,
            is_replay,
            obsidian_entry,
            escort_task: None,
        },
        ap_charged,
    )?;
    // 任务事件：消耗理智（与 live 开战同口径）。
    if let Some(package) = package {
        crate::mission::on_cost_ap(state, package, ap_charged)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// battleFinish
// ---------------------------------------------------------------------------

/// 失败结算把本关敌人写进 `dexNav.enemy.stage[stageId]`（参考实现失败分支）。
pub(crate) fn write_dex_enemy(
    state: &mut PlayerState,
    stage_id: &str,
    enemies: Vec<Value>,
) -> Result<(), RuleError> {
    let mut dex = match state.get(&["dexNav"]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    };
    let dex_map = dex.as_object_mut().expect("dex object");
    if !dex_map.get("enemy").map(Value::is_object).unwrap_or(false) {
        dex_map.insert("enemy".to_string(), json!({ "enemies": {}, "stage": {} }));
    }
    let enemy = dex_map
        .get_mut("enemy")
        .and_then(Value::as_object_mut)
        .expect("enemy object");
    if !enemy.get("stage").map(Value::is_object).unwrap_or(false) {
        enemy.insert("stage".to_string(), json!({}));
    }
    let stages = enemy
        .get_mut("stage")
        .and_then(Value::as_object_mut)
        .expect("enemy stage object");
    stages.insert(stage_id.to_string(), Value::Array(enemies));
    state.set_value(&["dexNav"], dex)?;
    Ok(())
}

/// 从解密后的战报里读战斗号 / 结算状态 / 击杀数。
pub(crate) fn report_fields(report: &Value) -> (String, i64, i64) {
    let battle_id = report
        .get("battleId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let complete_state = report
        .get("completeState")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    // checkKilledCnt 是校验标志（真实战报中击杀 41 时仍为 1），不是击杀数量。
    let kills = report
        .get("killCnt")
        .and_then(Value::as_i64)
        .or_else(|| {
            report
                .get("battleData")
                .and_then(|value| value.get("stats"))
                .and_then(|value| value.get("killedEnemiesCnt"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0)
        .max(0);
    (battle_id, complete_state, kills)
}

/// 从解密后的战报里取三路战斗统计（enemyStats 数组 / extraBattleInfo 对象 / totalHeal）。
fn battle_stats_payload(report: &Value) -> (Value, Value, i64) {
    let stats = report
        .get("battleData")
        .and_then(|value| value.get("stats"));
    let enemy_stats = stats
        .and_then(|value| value.get("enemyStats"))
        .cloned()
        .unwrap_or(Value::Null);
    let extra_info = stats
        .and_then(|value| value.get("extraBattleInfo"))
        .cloned()
        .unwrap_or(Value::Null);
    // totalHeal：活动累计治疗量勋章（ActivityBattleHeal）用；缺字段按 0 计。
    let total_heal = stats
        .and_then(|value| value.get("totalHeal"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    (enemy_stats, extra_info, total_heal)
}

pub(crate) fn merge_activity_battle_stats(report: &mut Value, battle_data: Option<&Value>) {
    let outer = battle_data.and_then(|data| data.get("stats"));
    let inner = report.pointer("/battleData/stats");
    let mut stats = serde_json::Map::new();
    for log in [outer, inner]
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        for (key, value) in log {
            let decoded = match value {
                Value::Null => None,
                Value::String(text) => {
                    Some(serde_json::from_str(text).unwrap_or_else(|_| value.clone()))
                }
                _ => Some(value.clone()),
            };
            if let Some(value) = decoded.filter(|value| !value.is_null()) {
                stats.insert(key.clone(), value);
            }
        }
    }
    if !stats.is_empty() && report.is_object() {
        if !report.get("battleData").is_some_and(Value::is_object) {
            report["battleData"] = json!({});
        }
        report["battleData"]["stats"] = Value::Object(stats);
    }
}

/// 普通关卡解密战报并按开战凭证结算。活动条件还会读取请求附带的战斗统计。
pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    battle_finish_checked(state, package, now, data, false, None, None)
}

pub fn battle_finish_with_stats(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
    battle_data: Option<&Value>,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    battle_finish_with_patterns(state, package, now, data, battle_data, None)
}

pub fn battle_finish_with_patterns(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
    battle_data: Option<&Value>,
    drop_patterns: Option<&drop_patterns::DropPatterns>,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    battle_finish_checked(state, package, now, data, false, battle_data, drop_patterns)
}

/// 只允许剿灭凭证从剿灭结算，拒绝请求在副本中验证，不消费凭证或留下部分变更。
pub fn campaign_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    let mut draft = state.fork();
    let outcome = battle_finish_checked(&mut draft, package, now, data, true, None, None)?;
    if outcome.applied { *state = draft; }
    Ok(outcome)
}

fn battle_finish_checked(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
    campaign_entry: bool,
    battle_data: Option<&Value>,
    drop_patterns: Option<&drop_patterns::DropPatterns>,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    let empty = StandardBattleFinishOutcome { result: 1, ..Default::default() };
    let Some(pending) = ext_get(state, &["battle", PENDING_BATTLE]) else {
        return Ok(empty);
    };
    let stage_id = pending
        .get("stageId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pending_battle = pending
        .get("battleId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let login_time = pending
        .get("loginTime")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| crate::tower::login_time_of(state));
    let mut report = crate::tower::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))?;
    let (battle_id, mut complete_state, kills) = report_fields(&report);
    if battle_id.is_empty() || battle_id != pending_battle {
        return Ok(empty);
    }
    if pending.get("settled").and_then(Value::as_i64) == Some(1) {
        return Ok(StandardBattleFinishOutcome {
            result: 1,
            ..Default::default()
        });
    }
    let Some(package) = package else {
        return Ok(empty);
    };
    if crate::boss_rush::stage_belongs(package, &stage_id)
        || crate::act_dp::stage_belongs(package, &stage_id)
        || crate::football::stage_belongs(package, &stage_id)
        || crate::act42d0::stage_belongs(package, &stage_id)
    {
        return Ok(empty);
    }
    let act24_id = pending
        .get("act24side")
        .and_then(|value| value.get("activityId"))
        .and_then(Value::as_str);
    let terra_battle = crate::act36side::is_stage(&stage_id);
    let brawl_battle = crate::act5d0::stage_belongs(&stage_id);
    let dorothy_battle = crate::act19side::stage_belongs(&stage_id);
    let mainss_activity = crate::mainss::activity_for_stage(package, &stage_id);
    let crystal_arrow_battle = act32side::stage_belongs(&stage_id);
    let arkodc_battle = crate::arkodc::standard_stage(&stage_id);
    let started_at = pending.get("ts").and_then(Value::as_i64).unwrap_or(now);
    let act9d0_retro = pending["act9d0Retro"].as_bool() == Some(true);
    let default_battle = !act9d0_retro
        && crate::default_activity::stage_open(package, &stage_id, started_at) == Some(true);
    let act9d0_edition = (!act9d0_retro && !default_battle)
        .then(|| crate::act9d0::edition_for_stage(package, &stage_id, started_at))
        .flatten()
        .filter(|id| !crate::act9d0::custom_edition(id));
    let mut interlock = if crate::interlock::stage_belongs(&stage_id) {
        let Some(settlement) = crate::interlock::Settlement::read(
            package, &pending, &stage_id, started_at, now,
        ) else {
            return Ok(empty);
        };
        Some(settlement)
    } else {
        None
    };
    if crystal_arrow_battle && !crystal_arrow::stage_open(package, &stage_id, started_at) {
        return Ok(empty);
    }
    if crate::arkodc::stage_belongs(&stage_id)
        && (!arkodc_battle || !crate::arkodc::stage_open(package, &stage_id, started_at)
            || !crate::arkodc::rewarding(package, now))
    {
        return Ok(empty);
    }
    let act27_id = volcano::stage_belongs(&stage_id)
        .then(|| volcano::edition(package, started_at, false))
        .flatten();
    if act24_id.is_some()
        || act27_id.is_some()
        || terra_battle
        || brawl_battle
        || dorothy_battle
        || mainss_activity == Some("act4mainss")
        || crystal_arrow_battle
        || act9d0_edition.is_some()
        || default_battle
        || arkodc_battle
        || crate::act25side::content::stage_belongs(&stage_id)
        || crate::act29side::stage_belongs(&stage_id)
        || crate::act38side::stage_belongs(&stage_id)
        || crate::act42side::stage_belongs(&stage_id)
        || snow_mountain::stage_belongs(&stage_id)
        || crate::act55side::stage_belongs(&stage_id)
        || interlock.is_some()
    {
        merge_activity_battle_stats(&mut report, battle_data);
    }
    let kills = if act27_id.is_some() || crystal_arrow_battle || arkodc_battle
        || act9d0_edition.is_some() || default_battle
    {
        report_fields(&report).2
    } else {
        kills
    };
    let obsidian_entry = pending_obsidian(&pending);
    let stage = if obsidian::is_stage(&stage_id) {
        let edition = obsidian_entry.map_or(ObsidianEdition::Permanent, |entry| entry.edition);
        resolve_obsidian_stage(package, &stage_id, edition, started_at).map(|(stage, _)| stage)
    } else if act9d0_retro {
        package.record("retro_table", "StageList", &stage_id)
            .map(|row| stage_from_record(package, &stage_id, &row, Some(started_at)))
    } else if crate::act12side::is_stage(&stage_id) {
        resolve_stage_at(package, &stage_id, now)
    } else {
        resolve_stage_at(package, &stage_id, started_at)
    };
    let Some(mut stage) = stage else {
        return Ok(empty);
    };
    let deepsea = pending.get("deepSea");
    let deepsea_group = deepsea.and_then(|facts| facts.get("group")).and_then(Value::as_str);
    if deepsea_group == Some(crate::act17side::RETRO) {
        let Some(row) = package.record(crate::retro::RETRO_TABLE, "StageList", &stage_id) else {
            return Ok(empty);
        };
        stage = stage_from_record(package, &stage_id, &row, Some(started_at));
    }
    if stage.is_campaign() != campaign_entry || !(1..=COMPLETE_STATE).contains(&complete_state) {
        return Ok(empty);
    }
    if crate::act21side::escort_stage(package, &stage_id) {
        let Some(task_id) = pending.get("escortTask").and_then(Value::as_str) else {
            return Ok(empty);
        };
        ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
        crate::act21side::complete_escort(
            state, package, started_at, &stage_id, task_id, complete_state,
            &report["battleData"]["stats"],
        )?;
        return Ok(StandardBattleFinishOutcome {
            applied: true,
            changed: true,
            stage_id: Some(stage_id),
            complete_state,
            ..Default::default()
        });
    }
    let campaign_kind = pending.get("campaignKind").and_then(Value::as_i64);
    let campaign_gain = if campaign_entry {
        let kind = campaign_kind
            .and_then(crate::campaign::CampaignStageKind::from_i64)
            .or_else(|| crate::campaign::validate_campaign_stage(state, package, now, &stage_id).ok());
        let Some(kind) = kind else { return Ok(empty); };
        let gain = crate::campaign::campaign_gain(package, &stage_id, kind, kills)?;
        let invalid_kills = report.get("killCnt").is_some_and(|v| v.as_i64().is_none_or(|n| n < 0));
        if invalid_kills || kills > crate::campaign::campaign_max_kills(package, &stage_id)? { return Ok(empty); }
        Some((kind, gain))
    } else { None };
    let is_practice = pending
        .get("isPractice")
        .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
        .unwrap_or(false);
    if let Some(settlement) = &mut interlock {
        if !is_practice {
            settlement.configure_trial(&mut stage, complete_state, &report)?;
        }
    }
    let ap_charged = pending
        .get("apCharged")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let continuous = pending.get("continuous").is_some();
    let multiple = pending.get("multipleTimes").map(|value| {
        value.as_i64()
            .filter(|times| (2..=continuous::MAX_ROUNDS).contains(times))
            .filter(|_| !continuous && !campaign_entry && !is_practice && ap_charged > 0)
            .ok_or_else(|| RuleError::internal("代理指挥+凭证无效"))
    }).transpose()?;
    if multiple.is_some() && (continuous::flag(&report, "giveUp") || continuous::flag(&report, "interrupt")) {
        complete_state = FAIL_STATE;
    }
    if continuous && complete_state >= 2 {
        let deferred = pending.get("apFailReturn").and_then(Value::as_i64).unwrap_or(0);
        if !continuous::debit_ap(state, now, deferred)? {
            return Err(RuleError::bad_request("剩余理智不足以结算本场连续代理"));
        }
        crate::mission::on_cost_ap(state, package, deferred)?;
        if pending["continuousApShield"].as_bool() == Some(true) {
            state.set_i64(&[DUNGEON, "stages", &stage.stage_id, "noCostCnt"], 1)?;
        }
    }
    let squad = pending.get("squad").cloned().unwrap_or(json!({}));
    let assist_friend = pending
        .get("assistFriend")
        .map(|value| {
            !value.is_null() && value.as_str().map(|text| !text.is_empty()).unwrap_or(true)
        })
        .unwrap_or(false);
    let is_replay = pending
        .get("isReplay")
        .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
        .unwrap_or(false);
    let auto_replay_cancelled = report
        .get("battleData")
        .and_then(|value| value.get("stats"))
        .and_then(|value| value.get("autoReplayCancelled"))
        .map(|value| value.as_bool() == Some(true) || value.as_i64().unwrap_or(0) != 0)
        .unwrap_or(false)
        || (multiple.is_some()
            && battle_data.and_then(|data| data.get("stats"))
                .is_some_and(|stats| continuous::flag(stats, "autoReplayCancelled")));
    let runs = multiple
        .filter(|_| complete_state == COMPLETE_STATE && !auto_replay_cancelled)
        .unwrap_or(1);
    let total_won_ap = ap_charged
        .checked_mul(runs)
        .ok_or_else(|| RuleError::internal("代理指挥+理智总额溢出"))?;
    if multiple.is_some() && complete_state >= 2 {
        if !continuous::debit_ap(state, now, total_won_ap)? {
            return Err(RuleError::bad_request("剩余理智不足以结算代理指挥+"));
        }
        crate::mission::on_cost_ap(state, package, total_won_ap)?;
    }
    ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
    if pending["entry"].as_str() == Some("quest") {
        let record = if act9d0_retro {
            package.record("retro_table", "StageList", &stage.stage_id)
        } else {
            stage_record_at(package, &stage.stage_id, started_at)
        };
        let eligible = complete_state == COMPLETE_STATE
            && !assist_friend
            && !is_practice
            && multiple.is_none()
            && (!is_replay || auto_replay_cancelled)
            && record.and_then(|row| row.bool("CanBattleReplay")) == Some(true);
        ext_set(state, &["battle", PENDING_BATTLE, "replaySaveEligible"], json!(eligible))?;
    }
    let mut outcome = StandardBattleFinishOutcome {
        applied: true,
        result: 0,
        stage_id: Some(stage.stage_id.clone()),
        mainss: mainss_activity.is_some(),
        complete_state,
        is_practice,
        campaign: stage.is_campaign(),
        campaign_kind: campaign_gain.as_ref().map(|(kind, _)| kind.as_i64()),
        kills,
        squad: squad.clone(),
        assist_friend,
        is_replay,
        auto_replay_cancelled,
        ..Default::default()
    };
    // —— 演习：只把关卡 state 0 → 1，不发奖、不返理智 ——
    if is_practice {
        let mut entry = read_stage_entry(state, &stage.stage_id);
        let state_before = get_i64_in(&entry, "state");
        if state_before == 0 {
            set_i64_in(&mut entry, "state", FAIL_STATE);
            outcome.state_after = FAIL_STATE;
        } else {
            outcome.state_after = state_before;
        }
        outcome.changed = true;
        write_stage_entry(state, &stage.stage_id, &entry)?;
        // 演习同样推进任务事件（参考实现 CompleteStage/CompleteStageAnyType 不受 isPractice 门控）。
        if complete_state >= 2 {
            crate::mission::on_battle_finish(
                state,
                package,
                now,
                &crate::mission::BattleMissionCtx {
                    stage_id: stage.stage_id.clone(),
                    complete_state,
                    kills,
                    is_practice,
                    is_replay,
                    assist_friend,
                    auto_replay_cancelled,
                    campaign: stage.is_campaign(),
                    complete_times: outcome.complete_times_delta,
                },
            )?;
        }
        return Ok(outcome);
    }
    if terra_battle {
        outcome.act36side_unlock = crate::act36side::record_discoveries(
            state,
            package,
            &stage.stage_id,
            started_at,
            &report["battleData"]["stats"],
        )?;
    }
    if act24_id == Some(crate::act24side::COLLAB_SEQUEL) {
        crate::act24side::record_encounters(state, package, &report["battleData"]["stats"])?;
    }
    if act20side::stage_belongs(&stage.stage_id) && act20side::active_id(package, started_at).is_some() {
        let (_, extra_info, _) = battle_stats_payload(&report);
        let accessories: Vec<String> = serde_json::from_value(pending["cartParts"].clone()).unwrap_or_default();
        outcome.act20side_missions = crate::mission::record_act20side_battle(
            state, package, started_at,
            &crate::mission::Act20sideBattle {
                stage_id: &stage.stage_id, stars: complete_state, kills, clears: i64::from(complete_state >= 2),
                extra_info: &extra_info, accessories: &accessories,
            },
        )?;
    }
    if let Some(id) = act27_id {
        volcano::record_campaign(state, package, id, &stage.stage_id, kills)?;
    }
    if crystal_arrow_battle {
        crystal_arrow::record_campaign(state, package, &stage.stage_id, started_at, kills)?;
    }
    if act9d0_edition.is_some() {
        crate::act9d0::record_campaign(state, package, started_at, now, &stage.stage_id, kills)?;
    }
    if arkodc_battle {
        crate::arkodc::record_campaign(state, package, &stage.stage_id, started_at, kills)?;
    }
    crate::mission::on_act3d0_enemy_kills(state, package, now, kills)?;
    if let Some(entry) = obsidian_entry.filter(|entry| entry.edition == ObsidianEdition::Original) {
        let refund = if complete_state == FAIL_STATE { entry.ticket_fail_return } else { 0 };
        crate::mission::on_act3d0_battle(
            state,
            package,
            now,
            &stage.stage_id,
            i64::from(complete_state >= 2),
            entry.ticket_cost - refund,
        )?;
    }
    let activity_battle = crate::act12side::is_stage(&stage.stage_id)
        .then(|| crate::act12side::active_id(package, now))
        .flatten();
    let charms: Vec<_> = pending.get("act12Charms")
        .and_then(Value::as_array)
        .into_iter().flatten()
        .filter_map(Value::as_str).map(str::to_owned).collect();
    let activity_battle = activity_battle.map(|activity_id| crate::act12side::MissionBattle {
        activity_id,
        stage_id: &stage.stage_id,
        complete_state,
        kills,
        charms: &charms,
        stats: report.get("battleData").and_then(|data| data.get("stats")),
    });
    // —— 失败：state 0 → 1、记录遭遇敌人、按 noCostCnt/ApFailReturn 返还理智 ——
    if complete_state == FAIL_STATE && !campaign_entry {
        let mut refund = if multiple.is_some() || continuous || stage.zone_id == year5::ZONE_ID || outcome.mainss || interlock.is_some() {
            pending.get("apFailReturn").and_then(Value::as_i64).unwrap_or(stage.ap_fail_return)
        } else {
            stage.ap_fail_return
        };
        let mut enemy_keys: Vec<Value> = report
            .get("battleData")
            .and_then(|value| value.get("stats"))
            .and_then(|value| value.get("enemyList"))
            .and_then(Value::as_object)
            .map(|map| map.keys().cloned().map(Value::String).collect())
            .unwrap_or_default();
        let mut wrote_dex = false;
        {
            let mut entry = read_stage_entry(state, &stage.stage_id);
            let state_before = get_i64_in(&entry, "state");
            if state_before == 0 {
                set_i64_in(&mut entry, "state", FAIL_STATE);
                outcome.state_after = FAIL_STATE;
                wrote_dex = true;
            } else {
                outcome.state_after = state_before;
            }
            let no_cost = get_i64_in(&entry, "noCostCnt");
            if no_cost > 0 && !continuous && multiple.is_none() {
                refund = stage.ap_cost;
                let next = no_cost - 1;
                set_i64_in(&mut entry, "noCostCnt", next);
                outcome.no_cost_cnt = Some(next);
            }
            write_stage_entry(state, &stage.stage_id, &entry)?;
        }
        if !wrote_dex {
            enemy_keys.clear();
        }
        outcome.write_dex = wrote_dex;
        outcome.enemies = enemy_keys
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let refund = refund.max(0).min(ap_charged);
        outcome.ap_fail_return = refund + multiple.map_or(0, |count| (count - 1) * ap_charged);
        outcome.changed = true;
        if !enemy_keys.is_empty() {
            write_dex_enemy(state, &stage.stage_id, enemy_keys)?;
        }
        if refund > 0 && !continuous && multiple.is_none() {
            grant_ap(state, now, refund)?;
        }
        crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap_charged.saturating_sub(refund))?;
        crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
            stage_id: &stage.stage_id,
            started_at,
            ap_spent: ap_charged.saturating_sub(refund),
            rank: complete_state,
            kills,
            campaign: false,
            squad: &squad,
        })?;
        if let Some(entry) = obsidian_entry {
            outcome.item_return =
                obsidian::refund_tickets(state, &entry, entry.ticket_fail_return)?;
        }
        if let Some(battle) = &activity_battle {
            crate::act12side::on_battle(state, package, now, battle)?;
            crate::medal_progress::settle_dossoles_medals(state, package, now)?;
        }
        return Ok(outcome);
    }
    // —— 胜利（completeState 2/3）——
    //
    // completeState 是客户端 `PlayerBattleRank`（FAIL=1 / PASS=2 / COMPLETE=3，CS 枚举无第 4 项），
    // 而落档的 `dungeon.stages[].state` 是 `PlayerStageState`（UNLOCKED=0 / PLAYED=1 / PASS=2 /
    // COMPLETE=3，CS 枚举同样只有 4 项）。参考实现照抄出来的「state==3 且 completeState==4
    // 算新纪录」分支既没有枚举依据，又会把 state 写成非法值 4（此后 3 星/4 星交替提交可反复
    // 触发首通奖励）。这里按枚举边界收敛：落档档位夹到 COMPLETE=3，首通只看「本次首次达到 3 星」。
    let victory_state = complete_state.clamp(1, COMPLETE_STATE);
    let (exp_scale, gold_scale) = match victory_state {
        COMPLETE_STATE => (1.2, 1.2),
        2 => (1.0, 1.0),
        _ => (0.0, 0.0),
    };
    let mut first_reward_bundles = stage.first_rewards.clone();
    let year5_drops = (!campaign_entry && stage.zone_id == year5::ZONE_ID)
        .then(|| year5::stages::temporary_drops(package, &stage.stage_id, started_at))
        .flatten();
    crate::mainss::first_rewards(package, &stage.stage_id, started_at, &mut first_reward_bundles);
    if dorothy_battle {
        crate::act19side::hidden::adjust_first_clear_rewards(
            &stage.stage_id,
            &mut first_reward_bundles,
        );
    }
    outcome.exp_scale = exp_scale;
    outcome.gold_scale = gold_scale;
    outcome.exp_gain = ((stage.exp_gain as f64 * exp_scale).floor() as i64).saturating_mul(runs);
    outcome.gold_gain = ((stage.gold_gain as f64 * gold_scale).floor() as i64).saturating_mul(runs);
    if let Some((_, gain)) = &campaign_gain {
        outcome.exp_scale = 1.0;
        outcome.gold_scale = 1.0;
        outcome.exp_gain = gain.exp_gain;
        outcome.gold_gain = gain.gold_gain;
        outcome.ap_fail_return = gain.ap_return.max(0).min(ap_charged);
        if outcome.ap_fail_return > 0 { grant_ap(state, now, outcome.ap_fail_return)?; }
    }
    if let Some(settlement) = &interlock {
        outcome.ap_fail_return = settlement.refund.min(ap_charged);
        outcome.interlock = settlement.drops.clone();
        if outcome.ap_fail_return > 0 {
            grant_ap(state, now, outcome.ap_fail_return)?;
        }
        let points = settlement.trial_points();
        if points > 0 {
            crate::interlock::grant_points(
                state,
                Some(package),
                now,
                &RewardBundle::new(crate::interlock::POINT, points, "ACTIVITY_ITEM"),
            )?;
        }
    }
    let main_buff = if campaign_entry {
        None
    } else {
        crate::mission::main_buff::battle_bonus(state, package, started_at, &stage)
    };
    let state_before = {
        let mut entry = read_stage_entry(state, &stage.stage_id);
        let state_before = get_i64_in(&entry, "state");
        let first_clear = state_before != COMPLETE_STATE && victory_state == COMPLETE_STATE;
        outcome.first_clear = first_clear;
        // 已 COMPLETE 的关卡不再回退（重复通关只更新通关次数，不改档位）。
        let state_after = if state_before != COMPLETE_STATE {
            victory_state
        } else {
            state_before
        };
        outcome.state_after = state_after;
        set_i64_in(&mut entry, "state", state_after);
        // 通关次数只按合法档位（PASS=2 / COMPLETE=3）累加；非法 completeState 不推进任何计数。
        if complete_state == 2 || complete_state == COMPLETE_STATE {
            let times = get_i64_in(&entry, "completeTimes").saturating_add(runs);
            set_i64_in(&mut entry, "completeTimes", times);
            outcome.complete_times_delta = runs;
        }
        write_stage_entry(state, &stage.stage_id, &entry)?;
        state_before
    };
    if complete_state >= 2 || campaign_entry {
        outcome.carving_unlock =
            crate::act35side::refresh(state, package, now, Some((&stage.stage_id, kills)))?;
    }
    if complete_state >= 2 {
        crate::quest::record_zone_mission(state, package, &stage.stage_id, victory_state, &report["battleData"]["stats"])?;
        crate::act13d5::on_stage_clear(state, package, now, &stage.stage_id)?;
        crate::act9d0::on_clear(state, package, now, &stage.stage_id)?;
        if brawl_battle {
            crate::mission::record_act5d0_battle(
                state, package, started_at, &stage.stage_id, victory_state,
                &report["battleData"]["stats"],
            )?;
        } else if stage.stage_id == crate::act5d0::MAIN_ENTRY && state_before < 2 {
            crate::act5d0::refresh(state, package, now)?;
        }
        if stage.stage_id == crate::act19side::MAIN_ENTRY && state_before < 2 {
            crate::act19side::refresh(state, package, now)?;
        }
        if dorothy_battle {
            crate::mission::record_act19side_battle(
                state, package, started_at, &stage.stage_id, complete_state,
            )?;
            crate::act19side::hidden::record_battle(
                state,
                package,
                &stage.stage_id,
                complete_state,
                &report["battleData"]["stats"],
            )?;
        }
        outcome.informant_unlock =
            crate::act44side::refresh(state, package, now, Some(&stage.stage_id))?;
        outcome.newspaper_unlocks =
            crate::act55side::refresh(state, package, now, Some(&stage.stage_id))?;
        outcome.tuning_unlock =
            crate::act29side::on_battle_clear(state, package, now, &stage.stage_id, state_before)?;
        if crystal_arrow_battle {
            outcome.trap_unlocks = crystal_arrow::record_clear(
                state, package, &stage.stage_id, started_at, complete_state,
            )?;
        }
        if snow_mountain::stage_belongs(&stage.stage_id) {
            outcome.snow_trap_unlocks = snow_mountain::record_trap_clear(
                state, package, started_at, &stage.stage_id,
            )?;
            crate::mission::record_act46side_battle(
                state, package, started_at, &stage.stage_id, complete_state,
            )?;
        }
    }
    if terra_battle {
        crate::mission::record_act36side_clear(
            state,
            package,
            started_at,
            &stage.stage_id,
            complete_state,
        )?;
    }
    if let Some(battle) = &activity_battle {
        crate::act12side::on_battle(state, package, now, battle)?;
    }
    if stage.stage_id == "act20side_tr01" && complete_state >= 2 {
        act20side::refresh_workshop(state, package, now)?;
    }
    if state_before < 2 && complete_state >= 2 && !campaign_entry {
        act20side::notify_workshop_unlock(state, package, &stage.stage_id, now)?;
    }
    if outcome.complete_times_delta > 0 && !campaign_entry {
        crate::mission::advance_act55side_missions(state, package, started_at, &stage.stage_id)?;
        outcome.tarot = crate::act54side::battle_clear(
            state, package, now, started_at, &stage, &battle_id, state_before >= 2,
        )?;
        if crate::act54side::stage_belongs(&stage.stage_id) {
            crate::mission::refresh_act54side_missions(state, package, started_at)?;
        }
    }
    // 六星关卡推演计分：行动完成时每个词条等级 1 分，重复只补尚未给出的等级；
    // 章节（里程碑组）之间互不继承。剿灭入口不参与。
    if !campaign_entry {
        let selected = six_star_selected_tags(state, &pending, &stage.stage_id);
        outcome.six_star_gain = crate::six_star::accrue_six_star_point(
            state,
            package,
            &stage.stage_id,
            complete_state,
            is_practice,
            &selected,
        )?;
    }
    // 解锁链：本次通关可能打开依赖本关的后续关卡（参考实现 scanUnlockChain，battle 模式）。
    if victory_state == 2 || victory_state == COMPLETE_STATE {
        if !act9d0_retro {
            crate::act9d0::record_participation(state, package, &stage.stage_id, started_at)?;
        }
        outcome.mainss |= crate::mainss::on_clear(state, package, &stage.stage_id, started_at, now)?;
        if mainss_activity == Some("act4mainss") {
            crate::mainline_clue::record_battle(state, package, &stage.stage_id, &report)?;
        }
        advance_main_stage_progress(state, package, now, &stage.stage_id)?;
        outcome.unlock_stages =
            scan_unlock_chain(state, package, &stage.stage_id, victory_state, now)?;
        if stage.stage_id == crate::default_activity::MAIN_ENTRY
            && crate::default_activity::rewarding(package, now)
        {
            crate::default_activity::refresh(state, package, now)?;
            crate::mission::refresh_default_activity_missions(state, package, now)?;
        }
        if arkodc_battle || (stage.stage_id == crate::arkodc::MAIN_STAGE && state_before < 2) {
            outcome.arkodc_push = crate::arkodc::on_stage_clear(
                state, package, now, &stage.stage_id, state_before < 2,
            )?;
        }
        outcome.firework_unlocks =
            crate::act38side::refresh(state, package, now, Some(&stage.stage_id))?;
        crate::act21side::on_public_stage_clear(state, package, &stage.stage_id, started_at)?;
        outcome.lone_trail_push = crate::act25side::on_stage_clear(state, package, now, &stage.stage_id)?;
        if stage.stage_id == act32side::MAIN_ENTRY {
            act32side::refresh(state, package, now)?;
        }
        if stage.stage_id == crate::act36side::MAIN_ENTRY
            && state_before < 2
            && crate::act36side::rewarding(package, now)
        {
            crate::act36side::refresh(state, package, now)?;
            outcome.act36side_entered = true;
        }
        if crate::act45side::stage_belongs(&stage.stage_id) {
            crate::mission::record_act45side_battle(state, package, started_at, &stage.stage_id, victory_state)?;
        } else if stage.stage_id == crate::act45side::MAIN_ENTRY {
            crate::mission::refresh_act45side_missions(state, package, now)?;
        }
        if crate::act45side::stage_belongs(&stage.stage_id) || stage.stage_id == crate::act45side::MAIN_ENTRY {
            outcome.act45side_push = crate::act45side::refresh(state, package, now)?;
        }
    }
    if outcome.complete_times_delta > 0
        && stage.stage_id.starts_with("act13side_")
        && crate::act13side::playing(package, now)
        && pending
            .get("entry")
            .and_then(Value::as_str)
            .is_none_or(|entry| entry == "quest")
    {
        outcome.act13side_daily_matches = Some(crate::act13side::battle::record_win(
            state,
            package,
            now,
            &stage.stage_id,
            victory_state,
            &report["battleData"]["stats"],
            &squad,
        )?);
    }
    outcome.changed = true;
    if outcome.gold_gain > 0 {
        let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
        state.set_i64(&["status", "gold"], gold.saturating_add(outcome.gold_gain))?;
        outcome.rewards.push(GrantedItem {
            id: GOLD_ID.to_string(),
            count: outcome.gold_gain,
            ty: GOLD_TYPE.to_string(),
        });
    }
    grant_player_exp(state, Some(package), outcome.exp_gain)?;
    let mainline_bp = if !campaign_entry {
        crate::mainline_bp::settle_battle(
            state, package, started_at, now, &stage, total_won_ap, victory_state == COMPLETE_STATE,
        )?
    } else {
        crate::mainline_bp::BattleBonus::default()
    };
    outcome.mainline_bp = mainline_bp.active;
    outcome.main_buff = main_buff.is_some();
    if !campaign_entry && victory_state >= 2 {
        outcome.main_buff |= crate::mission::main_buff::on_clear(state, package, now, &stage)?;
    }
    // 实际发放的掉落写入 WAL，重放使用已记录的奖励。
    let mut first_rewards_for_battle = Vec::new();
    let mut drops = Vec::new();
    let mut unusual = Vec::new();
    let mut additional = Vec::new();
    let mut furniture = Vec::new();
    for round in 0..runs {
        let battle_id = if round == 0 { battle_id.clone() } else { format!("{battle_id}:multiple:{round}") };
        // 额外场次只生成常规掉落；首通候选仍只来自真正的战报。
        let mut first_reward_bundles = if round == 0 {
            std::mem::take(&mut first_reward_bundles)
        } else {
            Vec::new()
        };
        let (mut drop_bundles, mut unusual_bundles, mut additional_bundles, mut furniture_bundles) =
            if campaign_entry {
                Default::default()
            } else if let Some((normal, furniture)) = crate::act19side::drops::roll(
                package, started_at, &stage.stage_id, &battle_id, victory_state,
            ) {
                (normal, Vec::new(), Vec::new(), furniture)
            } else if let Some((normal, furniture)) = crate::arkodc::roll_drops(
                package, &stage.stage_id, &battle_id, victory_state,
            ) {
                (normal, Vec::new(), Vec::new(), furniture)
            } else {
                drop_patterns.filter(|_| victory_state == COMPLETE_STATE)
                    .and_then(|patterns| patterns.roll(&stage, &battle_id, started_at))
                    .unwrap_or_else(|| roll_stage_drops(&stage, &battle_id, victory_state))
            };
        if let Some(drop_info) = year5_drops.filter(|_| victory_state == COMPLETE_STATE) {
            let (first, regular) = year5::stages::token_rewards(drop_info, ap_charged);
            if first > 0 {
                first_reward_bundles.push(RewardBundle::new(year5::COIN_ID, first, "ACTIVITY_ITEM"));
            }
            if regular > 0 {
                unusual_bundles.push(RewardBundle::new(year5::COIN_ID, regular, "ACTIVITY_ITEM"));
            }
        }
        if !campaign_entry {
            if brawl_battle {
                crate::act5d0::adjust_drops(
                    package, started_at, &stage.stage_id, &battle_id, victory_state, &mut drop_bundles,
                );
            }
            if victory_state == COMPLETE_STATE {
                outcome.mainss |= crate::mainss::repeat_rewards(
                    state, package, &stage, started_at, ap_charged, &mut unusual_bundles,
                );
            }
            if crate::story_collection::entered(state) {
                outcome.story_collection |= crate::story_collection::adjust_drops(
                    package, started_at, &stage, victory_state, ap_charged,
                    &mut first_reward_bundles, &mut unusual_bundles, &mut additional_bundles,
                );
                outcome.story_collection |= crate::story_collection::legacy::adjust_drops(
                    package, started_at, &stage, victory_state, ap_charged,
                    &mut first_reward_bundles, &mut unusual_bundles, &mut additional_bundles,
                );
            }
            if stage.stage_id == crate::story_collection::MAIN_ENTRY
                && crate::story_collection::has_open_rewards(package, now)
            {
                crate::story_collection::refresh(state, package, now)?;
                outcome.story_collection = true;
            }
            crate::act38side::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act44side::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            snow_mountain::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act13d5::adjust_drops(
                package,
                started_at,
                &stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            if default_battle {
                crate::default_activity::adjust_drops(
                    package, started_at, &stage, victory_state,
                    &mut first_reward_bundles, &mut drop_bundles,
                );
            } else if !act9d0_retro {
                crate::act9d0::adjust_drops(
                    package, started_at, &stage, victory_state,
                    &mut first_reward_bundles, &mut drop_bundles,
                );
            }
            crate::act29side::adjust_stage_drops(
                package, started_at, &stage, victory_state, &battle_id,
                &mut first_reward_bundles, &mut drop_bundles, &mut additional_bundles,
            );
            crystal_arrow::adjust_drops(
                package, started_at, &stage, victory_state,
                &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act11d0::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            if dorothy_battle {
                crate::act19side::adjust_drops(
                    package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
                );
            }
            crate::act12side::adjust_drops(
                package, now, &stage, victory_state, &battle_id,
                &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act13side::battle::adjust_stage_drops(
                package,
                now,
                &stage,
                victory_state,
                &mut first_reward_bundles,
                &mut drop_bundles,
            );
            cart::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act21side::economy::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act25side::content::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act45side::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            volcano::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            if terra_battle {
                crate::act36side::adjust_drops(
                    &stage,
                    victory_state,
                    &battle_id,
                    &mut first_reward_bundles,
                    &mut drop_bundles,
                );
            }
            crate::act42side::economy::adjust_drops(
                package, started_at, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
            );
            crate::act54side::adjust_drops(
                package, started_at, &stage, victory_state, &battle_id,
                &mut first_reward_bundles, &mut drop_bundles,
            );
            if arkodc_battle {
                crate::arkodc::adjust_drops(
                    package, &stage, victory_state, &mut first_reward_bundles, &mut drop_bundles,
                );
            }
            crate::act55side::adjust_drops(
                package, started_at, &stage, victory_state, &battle_id,
                &mut first_reward_bundles, &mut drop_bundles, &mut furniture_bundles,
            );
        }
        if let Some(entry) = obsidian_entry {
            obsidian::add_drops(
                entry.edition,
                &stage.stage_id,
                victory_state,
                started_at,
                (seeded_stage_drop(&battle_id, &stage.stage_id, 0) % 3) as i64 - 1,
                &mut first_reward_bundles,
                &mut unusual_bundles,
            );
        }
        if let Some(group) = deepsea_group {
            let compass = if group == crate::act17side::ORIGINAL {
                crate::act17side::ORIGINAL_COMPASS
            } else {
                crate::act17side::REISSUE_COMPASS
            };
            for bundle in &mut first_reward_bundles {
                if crate::act17side::compass_group(&bundle.id).is_some() {
                    bundle.id = compass.to_owned();
                    bundle.count = crate::act17side::first_compass(&stage.stage_id, stage.ap_cost);
                }
            }
            for bundle in &mut drop_bundles {
                if crate::act17side::compass_group(&bundle.id).is_some() {
                    bundle.id = compass.to_owned();
                    bundle.count = if victory_state == COMPLETE_STATE { stage.ap_cost } else { stage.ap_cost / 2 };
                }
            }
        }
        if round == 0 {
            first_rewards_for_battle = first_reward_bundles;
        }
        drops.extend(drop_bundles);
        unusual.extend(unusual_bundles);
        additional.extend(additional_bundles);
        furniture.extend(furniture_bundles);
    }
    let mut first_reward_bundles = first_rewards_for_battle;
    let (drop_bundles, mut unusual_bundles, additional_bundles, furniture_bundles) =
        (drops, unusual, additional, furniture);
    if outcome.first_clear && act9d0_retro {
        crate::retro_pass::record_clear(state, package, &stage.stage_id, started_at)?;
    }
    if let Some(settlement) = &interlock {
        settlement.rewards(victory_state, &mut first_reward_bundles, &mut unusual_bundles);
    }
    if outcome.first_clear && !first_reward_bundles.is_empty() {
        outcome.first_rewards = grant_rewards(state, Some(package), now, &first_reward_bundles)?;
    }
    if !drop_bundles.is_empty() {
        outcome.drop_rewards = grant_rewards(state, Some(package), now, &drop_bundles)?;
        crate::grant::merge_items(&mut outcome.rewards, outcome.drop_rewards.clone());
    }
    if !unusual_bundles.is_empty() {
        outcome.unusual_rewards = grant_rewards(state, Some(package), now, &unusual_bundles)?;
    }
    if mainline_bp.points > 0 {
        outcome.unusual_rewards.push(crate::mainline_bp::fragment_item(mainline_bp.points));
    }
    if !additional_bundles.is_empty() {
        outcome.additional_rewards = grant_rewards(state, Some(package), now, &additional_bundles)?;
    }
    if !furniture_bundles.is_empty() {
        outcome.furniture_rewards = grant_rewards(state, Some(package), now, &furniture_bundles)?;
    }
    if activity_battle.is_some() {
        crate::medal_progress::settle_dossoles_medals(state, package, now)?;
    }
    // 出战干员信赖：3 星按 CompleteFavor，普通通关按 PassFavor（缺省 ApCost）。
    outcome.favor_gain = match victory_state {
        COMPLETE_STATE => stage.complete_favor.max(0),
        2 => stage.pass_favor.max(0),
        _ => 0,
    }.saturating_mul(runs);
    if let Some((_, gain)) = &campaign_gain { outcome.favor_gain = gain.favor; }
    if let Some(entry) = obsidian_entry {
        if outcome.favor_gain > 0 {
            outcome.obsidian_favor_bonus = squad_inst_ids(&squad)
                .into_iter()
                .filter(|inst| {
                    state
                        .get_str(&["troop", "chars", &inst.to_string(), "charId"])
                        .is_some_and(|id| obsidian::favor_boost(package, entry.edition, started_at, &id))
                })
                .collect();
        }
    }
    let casimir_boost = crate::act13d5::battle_favor(Some(package), started_at, &stage.stage_id);
    let collection_boost = if !campaign_entry && crate::story_collection::entered(state) {
        crate::story_collection::battle_favor(Some(package), started_at, &stage.stage_id)
    } else {
        Vec::new()
    };
    outcome.story_collection |= !collection_boost.is_empty();
    let year5_favor = if campaign_entry || outcome.campaign {
        &[][..]
    } else {
        year5::favor_bonus(package, &stage.stage_id, started_at)
    };
    let boosted_chars = if let Some(id) = act24_id {
        crate::act24side::favor(id)
    } else if act27_id.is_some() {
        volcano::FAVOR.as_slice()
    } else if activity_battle.is_some() {
        crate::act12side::FAVOR.as_slice()
    } else if outcome.act13side_daily_matches.is_some() {
        crate::act13side::FAVOR_CHARS
    } else if !year5_favor.is_empty() {
        year5_favor
    } else {
        casimir_boost.as_slice()
    };
    let stage_activity_boost = if default_battle {
        crate::default_activity::battle_favor(package, &stage.stage_id, started_at)
    } else if act9d0_edition.is_some() {
        crate::act9d0::battle_favor(package, &stage.stage_id, started_at)
    } else {
        Vec::new()
    };
    let combined_boost;
    let boosted_chars = if collection_boost.is_empty() && stage_activity_boost.is_empty() {
        boosted_chars
    } else {
        combined_boost = boosted_chars.iter().copied().chain(collection_boost).chain(stage_activity_boost)
            .collect::<Vec<_>>();
        combined_boost.as_slice()
    };
    if let Some(group) = deepsea_group {
        apply_deepsea_favor(state, &squad, group, outcome.favor_gain);
    } else {
        let mainss_favored = crate::mainss::favored(package, &stage, started_at);
        outcome.mainss |= !mainss_favored.is_empty();
        apply_battle_favor(
            state, Some(package), started_at, &stage.stage_id, &squad, outcome.favor_gain,
            &outcome.obsidian_favor_bonus, boosted_chars, mainline_bp.active.then_some(&mainline_bp),
            main_buff.as_ref(),
            mainss_favored,
        );
    }
    // 剿灭关：击杀数计入每周合成玉进度并按上限发放 4003。
    if let Some((kind, _)) = campaign_gain {
        outcome.campaign_fee_before = crate::campaign::campaign_budget(state, package, now).0;
        let gained = crate::campaign::accrue_campaign_result(
            state, package, now, &stage.stage_id, kind, kills, !assist_friend && !auto_replay_cancelled,
        )?;
        outcome.campaign_gained = gained;
        outcome.campaign_fee_after = outcome.campaign_fee_before + gained;
        if gained > 0 {
            grant_rewards(
                state,
                Some(package),
                now,
                &[RewardBundle::new(
                    CAMPAIGN_DIAMOND_ID,
                    gained,
                    CAMPAIGN_DIAMOND_TYPE,
                )],
            )?;
        }
    }
    // 干员密录（悖论模拟）关卡：胜利时发放手册首通奖励并写 troop.addon 进度。
    // 手册关卡不在 StageTable，上面按最小关卡片段结算（零理智/经验/金币/信赖）。
    if complete_state == 2 || complete_state == COMPLETE_STATE {
        if let Some(meta) = paradox_meta(package, &stage.stage_id) {
            if outcome.first_clear && !meta.rewards.is_empty() {
                let granted = grant_rewards(state, Some(package), now, &meta.rewards)?;
                outcome.first_rewards.extend(granted);
            }
            let (value, _) = write_paradox_addon(state, now, &meta, complete_state)?;
            outcome.addon = Some(ParadoxAddon {
                char_id: meta.char_id,
                stage_id: meta.stage_id,
                value,
            });
        }
    }
    if outcome.complete_times_delta > 0 && !campaign_entry && !outcome.campaign {
        let year5_points = year5::record_ap(
            state,
            package,
            started_at,
            &stage.stage_id,
            total_won_ap.saturating_sub(outcome.ap_fail_return),
            pending.get("isRetro").and_then(Value::as_bool) == Some(true),
        )?;
        outcome.year5_settled = year5_points || year5_drops.is_some() || !year5_favor.is_empty();
    }
    // 任务进度：关卡通关 / 助战 / 代理 / 接管 / 剿灭 / 击杀事件
    // （语义对齐参考实现 mission/templates/stage.ts 的分支口径）。
    crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, total_won_ap.saturating_sub(outcome.ap_fail_return))?;
    crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
        stage_id: &stage.stage_id,
        started_at,
        ap_spent: total_won_ap.saturating_sub(outcome.ap_fail_return),
        rank: complete_state,
        kills,
        campaign: stage.is_campaign(),
        squad: &squad,
    })?;
    let mission_ctx = crate::mission::BattleMissionCtx {
        stage_id: stage.stage_id.clone(),
        complete_state,
        kills,
        is_practice,
        is_replay,
        assist_friend,
        auto_replay_cancelled,
        campaign: stage.is_campaign(),
        complete_times: outcome.complete_times_delta,
    };
    if complete_state >= 2 {
        crate::mission::mission_only::record_battle(
            state,
            package,
            now,
            total_won_ap.saturating_sub(outcome.ap_fail_return),
            kills,
        )?;
        crate::mission::on_newcomer_unlock(state, package, &stage.stage_id, now)?;
        crate::mission::on_battle_finish(
            state,
            package,
            now,
            &mission_ctx,
        )?;
    }
    // 单场战斗统计类勋章（PassStageKilled / SimpleCountMore 等）：按本场战报的
    // enemyStats 与 extraBattleInfo 即时判定（达成型），返回本场新达成的勋章 id。
    let (enemy_stats, extra_info, total_heal) = battle_stats_payload(&report);
    if default_battle {
        crate::mission::record_default_activity_battle(state, package, &mission_ctx)?;
    }
    if act9d0_edition.is_some() {
        crate::mission::record_act9d0_battle(
            state, package, started_at, &mission_ctx, &extra_info, &enemy_stats,
        )?;
    }
    if crate::act42side::stage_belongs(&stage.stage_id) {
        let own_chars = squad_inst_ids(&squad).into_iter().filter_map(|inst| {
            state.get_str(&["troop", "chars", &inst.to_string(), "charId"])
        }).collect::<Vec<_>>();
        outcome.gunsmith_push = crate::act42side::settle_battle(
            state, package, now, &stage.stage_id, victory_state, &report["battleData"]["stats"], &own_chars,
        )?;
        crate::mission::record_gunsmith_battle(state, package, started_at, &stage.stage_id, victory_state)?;
    }
    if crate::act25side::content::stage_belongs(&stage.stage_id) {
        crate::act25side::settle_battle(
            state, package, now, &stage.stage_id, complete_state, &report["battleData"]["stats"],
        )?;
    }
    if let Some(id) = act27_id {
        crate::mission::record_act27side_battle(
            state, package, id,
            &crate::mission::Act27sideBattle {
                stage: &stage.stage_id,
                rank: victory_state,
                enemy_stats: &enemy_stats,
                extra_info: &extra_info,
            },
        )?;
    }
    if let Some(id) = act24_id {
        outcome.act24side = crate::act24side::finish_battle(
            state,
            package,
            &crate::act24side::MissionBattle {
                id,
                started: started_at,
                now,
                stage: &stage.stage_id,
                battle_id: &battle_id,
                rank: complete_state,
                first_clear: outcome.first_clear,
                enemy_stats: &enemy_stats,
                extra_info: &extra_info,
            },
        )?;
    }
    if crate::act21side::stage_belongs(&stage.stage_id) {
        crate::mission::record_siracusano_battle(
            state, package, started_at,
            &crate::mission::SiracusanoBattle {
                stage: &stage.stage_id,
                rank: victory_state,
                enemy_stats: &enemy_stats,
                extra_info: &extra_info,
                char_stats: &report["battleData"]["stats"]["charStats"],
                squad: &squad,
            },
        )?;
        crate::medal_progress::settle_siracusano_medals(state, package, started_at)?;
    }
    crate::mission::record_lone_trail_battle(
        state, package, started_at, &stage.stage_id, victory_state,
    )?;
    if crate::act29side::stage_belongs(&stage.stage_id) {
        crate::mission::record_act29side_battle(
            state, package, started_at, &stage.stage_id, victory_state, &extra_info,
        )?;
    }
    crate::mission::record_informant_battle(state, package, started_at, &stage.stage_id, victory_state)?;
    crate::mission::record_firework_battle(state, package, started_at, &stage.stage_id, victory_state)?;
    if crate::act11d0::stage_belongs(&stage.stage_id) {
        outcome.wolumonde_missions = crate::mission::record_wolumonde_battle(
            state,
            package,
            started_at,
            &crate::mission::WolumondeBattle {
                stage: &stage.stage_id,
                rank: complete_state,
                kills,
                squad_size: squad_inst_ids(&squad).len() + usize::from(assist_friend),
                enemy_stats: &enemy_stats,
                extra_info: &extra_info,
            },
        )?;
    }
    let tech = deepsea.and_then(|facts| facts.get("tech")).and_then(Value::as_array)
        .map(|tech| tech.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>());
    if let Some(group) = deepsea_group.filter(|_| complete_state >= 2) {
        let compass = outcome.first_rewards.iter().chain(&outcome.drop_rewards)
            .filter(|item| crate::act17side::compass_group(&item.id) == Some(group))
            .map(|item| item.count).sum();
        let facts = crate::act17side::BattleFacts {
            group: group.to_owned(),
            tech: tech.clone(),
            enemy: enemy_stats.clone(),
            extra: extra_info.clone(),
            compass,
        };
        crate::act17side::settle_battle(state, package, now, &stage.stage_id, complete_state, &facts)?;
        outcome.deepsea = Some(facts);
    }
    let medal_outcome = crate::medal_progress::record_battle_stats(
        state,
        package,
        now,
        started_at,
        &crate::medal_progress::BattleMedalStats {
            stage_id: &stage.stage_id,
            complete_state,
            enemy_stats: &enemy_stats,
            char_stats: &report["battleData"]["stats"]["charStats"],
            extra_info: &extra_info,
            total_heal,
            deepsea_tech: tech.as_deref(),
        },
    )?;
    outcome.medals = medal_outcome.achieved;
    outcome.medal_counters = medal_outcome.counters;
    outcome.medal_vals = medal_outcome.vals;
    if complete_state >= 2 {
        if stage.zone_id == year5::ZONE_ID {
            outcome.fifth_anniv_settled = crate::fifth_anniv::on_battle_clear(
                state,
                package,
                now,
                &stage.stage_id,
                complete_state,
                &squad,
            )?;
        }
        if let Some(stats) = report
            .get("battleData")
            .and_then(|value| value.get("stats"))
        {
            let advances = crate::equipment_mission::record_battle_progress(
                state,
                package,
                &crate::equipment_mission::EquipBattleInput {
                    stage_id: &stage.stage_id,
                    complete_state,
                    squad: &squad,
                    assist_char: pending.get("assistFriend").and_then(Value::as_str),
                    stats,
                },
            )?;
            outcome.equip_missions = advances;
        }
    }
    if let Some(settlement) = &interlock {
        settlement.on_clear(state, package, now, &pending, &stage_id, &outcome)?;
    }
    if let Some(count) = multiple {
        outcome.ap_fail_return += (count - runs) * ap_charged;
    }
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// battleFinish 的 WAL 重放
// ---------------------------------------------------------------------------

fn pending_obsidian(pending: &Value) -> Option<ObsidianBattleEntry> {
    serde_json::from_value(pending.get("obsidian")?.clone()).ok()
}

/// battleFinish 的 WAL 重放：恢复实际奖励、退款、信赖与关卡进度。
pub fn battle_finish_replay(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    replay: &FinishReplay<'_>,
) -> Result<(), RuleError> {
    ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
    if replay.is_practice {
        let mut entry = read_stage_entry(state, replay.stage_id);
        let state_before = get_i64_in(&entry, "state");
        if state_before == 0 {
            set_i64_in(&mut entry, "state", FAIL_STATE);
        }
        write_stage_entry(state, replay.stage_id, &entry)?;
        // 演习同样推进任务事件（与 live 路径一致）。
        if replay.complete_state >= 2 {
            if let Some(package) = package {
                crate::mission::on_battle_finish(
                    state,
                    package,
                    now,
                    &crate::mission::BattleMissionCtx {
                        stage_id: replay.stage_id.to_string(),
                        complete_state: replay.complete_state,
                        kills: replay.kills,
                        is_practice: true,
                        is_replay: replay.is_replay,
                        assist_friend: replay.assist_friend,
                        auto_replay_cancelled: replay.auto_replay_cancelled,
                        campaign: replay.campaign,
                        complete_times: replay.complete_times_delta,
                    },
                )?;
            }
        }
        return Ok(());
    }
    let pending = ext_get(state, &["battle", PENDING_BATTLE]).unwrap_or(Value::Null);
    let started_at = pending
        .get("ts")
        .and_then(Value::as_i64)
        .unwrap_or(now);
    {
        let mut entry = read_stage_entry(state, replay.stage_id);
        set_i64_in(&mut entry, "state", replay.state_after);
        if replay.complete_times_delta != 0 {
            let times = get_i64_in(&entry, "completeTimes") + replay.complete_times_delta;
            set_i64_in(&mut entry, "completeTimes", times);
        }
        if let Some(next) = replay.no_cost_cnt {
            set_i64_in(&mut entry, "noCostCnt", next);
        }
        write_stage_entry(state, replay.stage_id, &entry)?;
    }
    if let Some(package) = package {
        let ap_charged = pending.get("apCharged").and_then(Value::as_i64).unwrap_or(0);
        crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
            stage_id: replay.stage_id,
            started_at,
            ap_spent: ap_charged.saturating_sub(replay.ap_fail_return),
            rank: replay.complete_state,
            kills: replay.kills,
            campaign: replay.campaign,
            squad: replay.squad,
        })?;
        let crystal_arrow_battle = act32side::stage_belongs(replay.stage_id);
        if crystal_arrow_battle {
            crystal_arrow::record_campaign(state, package, replay.stage_id, started_at, replay.kills)?;
        }
        if replay.stage_id == "act20side_tr01" && replay.complete_state >= 2 {
            act20side::refresh_workshop(state, package, now)?;
        }
        crate::mission::on_act3d0_enemy_kills(state, package, now, replay.kills)?;
        if let Some(entry) = ext_get(state, &["battle", PENDING_BATTLE])
            .as_ref()
            .and_then(pending_obsidian)
            .filter(|entry| entry.edition == ObsidianEdition::Original)
        {
            crate::mission::on_act3d0_battle(
                state,
                package,
                now,
                replay.stage_id,
                replay.complete_times_delta,
                entry.ticket_cost.saturating_sub(replay.obsidian_ticket_refund),
            )?;
        }
        if replay.complete_state >= 2 || replay.campaign_kind.is_some() {
            crate::act35side::refresh(state, package, now, Some((replay.stage_id, replay.kills)))?;
        }
        if replay.complete_state >= 2 {
            crate::act13d5::on_stage_clear(state, package, now, replay.stage_id)?;
            crate::act44side::refresh(state, package, now, Some(replay.stage_id))?;
            crate::act55side::refresh(state, package, now, Some(replay.stage_id))?;
            if crystal_arrow_battle {
                crystal_arrow::record_clear(state, package, replay.stage_id, started_at, replay.complete_state)?;
            }
            if snow_mountain::stage_belongs(replay.stage_id) {
                snow_mountain::record_trap_clear(state, package, started_at, replay.stage_id)?;
                crate::mission::record_act46side_battle(
                    state, package, started_at, replay.stage_id, replay.complete_state,
                )?;
            }
        }
        if replay.complete_state == 2 || replay.complete_state == COMPLETE_STATE {
            advance_main_stage_progress(state, package, now, replay.stage_id)?;
            scan_unlock_chain(state, package, replay.stage_id, replay.complete_state, now)?;
            if replay.stage_id == act32side::MAIN_ENTRY {
                crate::act21side::on_public_stage_clear(state, package, replay.stage_id, started_at)?;
                act32side::refresh(state, package, now)?;
            }
        }
        if let Some(matches) = replay.act13side_daily_matches {
            crate::act13side::battle::replay_win(
                state,
                package,
                now,
                replay.stage_id,
                replay.complete_state,
                matches,
            )?;
        }
        if !replay.campaign {
            let selected = six_star_selected_tags(state, &pending, replay.stage_id);
            crate::six_star::accrue_six_star_point(
                state,
                package,
                replay.stage_id,
                replay.complete_state,
                replay.is_practice,
                &selected,
            )?;
        }
    }
    if replay.write_dex && !replay.enemies.is_empty() {
        let enemies: Vec<Value> = replay.enemies.iter().cloned().map(Value::String).collect();
        write_dex_enemy(state, replay.stage_id, enemies)?;
    }
    if replay.ap_fail_return > 0 {
        grant_ap(state, now, replay.ap_fail_return)?;
    }
    if replay.gold_gain > 0 {
        let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
        state.set_i64(&["status", "gold"], gold.saturating_add(replay.gold_gain))?;
    }
    grant_player_exp(state, package, replay.exp_gain)?;
    if replay.first_clear && !replay.first_rewards.is_empty() {
        grant_rewards(state, package, now, replay.first_rewards)?;
    }
    if !replay.drop_rewards.is_empty() {
        grant_rewards(state, package, now, replay.drop_rewards)?;
    }
    for bundles in [
        replay.unusual_rewards,
        replay.additional_rewards,
        replay.furniture_rewards,
    ] {
        if !bundles.is_empty() {
            grant_rewards(state, package, now, bundles)?;
        }
    }
    if replay.obsidian_ticket_refund > 0 {
        if let Some(entry) = ext_get(state, &["battle", PENDING_BATTLE])
            .as_ref()
            .and_then(pending_obsidian)
        {
            obsidian::refund_tickets(state, &entry, replay.obsidian_ticket_refund)?;
        }
    }
    let casimir_boost = crate::act13d5::battle_favor(package, now, replay.stage_id);
    let boosted_chars = if replay.act13side_daily_matches.is_some() {
        crate::act13side::FAVOR_CHARS
    } else {
        casimir_boost.as_slice()
    };
    let deepsea = ext_get(state, &["battle", PENDING_BATTLE, "deepSea"]);
    let deepsea_group = deepsea.as_ref().and_then(|facts| facts.get("group")).and_then(Value::as_str);
    if let Some(group) = deepsea_group {
        apply_deepsea_favor(state, replay.squad, group, replay.favor_gain);
    } else {
        apply_battle_favor(
            state, package, started_at, replay.stage_id, replay.squad, replay.favor_gain,
            replay.obsidian_favor_bonus, boosted_chars, None, None, &[],
        );
    }
    if let Some(addon) = replay.addon {
        state.set_value(
            &[
                "troop",
                "addon",
                addon.char_id.as_str(),
                "stage",
                addon.stage_id.as_str(),
            ],
            addon.value.clone(),
        )?;
    }
    if replay.complete_state >= 2 {
        if let Some(package) = package {
            let ap_charged = pending.get("apCharged").and_then(Value::as_i64).unwrap_or(0);
            crate::mission::mission_only::record_battle(
                state,
                package,
                now,
                ap_charged.saturating_sub(replay.ap_fail_return),
                replay.kills,
            )?;
            crate::mission::on_newcomer_unlock(state, package, replay.stage_id, now)?;
            crate::mission::on_battle_finish(
                state,
                package,
                now,
                &crate::mission::BattleMissionCtx {
                    stage_id: replay.stage_id.to_string(),
                    complete_state: replay.complete_state,
                    kills: replay.kills,
                    is_practice: replay.is_practice,
                    is_replay: replay.is_replay,
                    assist_friend: replay.assist_friend,
                    auto_replay_cancelled: replay.auto_replay_cancelled,
                    campaign: replay.campaign,
                    complete_times: replay.complete_times_delta,
                },
            )?;
        }
    }
    if replay.campaign && (replay.campaign_kind.is_some() || replay.complete_state >= 2) {
        if let Some(package) = package {
            let ap = pending.get("apCharged").and_then(Value::as_i64).unwrap_or(0);
            crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap.saturating_sub(replay.ap_fail_return))?;
            let gained = if let Some(kind) = replay.campaign_kind.and_then(crate::campaign::CampaignStageKind::from_i64) {
                crate::campaign::accrue_campaign_result(
                    state, package, now, replay.stage_id, kind, replay.kills,
                    !replay.assist_friend && !replay.auto_replay_cancelled,
                )?
            } else {
                crate::campaign::legacy::accrue_kills(state, package, now, replay.stage_id, replay.kills)?
            };
            if gained > 0 {
                grant_rewards(
                    state,
                    Some(package),
                    now,
                    &[RewardBundle::new(
                        CAMPAIGN_DIAMOND_ID,
                        gained,
                        CAMPAIGN_DIAMOND_TYPE,
                    )],
                )?;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 战斗回放（/quest/getBattleReplay、/quest/saveBattleReplay）
// ---------------------------------------------------------------------------

/// 回放存储键（`dnExt.battle.replays[stageId]`）。
///
/// 参考实现把回放放账号库 replays 表（本仓没有独立账号库），这里落在服务端专用分区
/// `dnExt`（不下发客户端），随 WAL 一起重放。
pub const BATTLE_REPLAYS: &str = "replays";

/// 最近一次开战凭证（不随结算删除）：battleId → stageId 的反查来源。
pub const LAST_BATTLE: &str = "lastBattle";

/// 用 battleStart 凭证把 battleId 映射回 stageId（优先在途凭证，其次最近一次开战记录）。
pub fn replay_stage_for_battle(state: &mut PlayerState, battle_id: &str) -> Option<String> {
    for key in [PENDING_BATTLE, LAST_BATTLE] {
        if state.get_str(&[EXT, "battle", key, "battleId"]).as_deref() != Some(battle_id) {
            continue;
        }
        return state.get_str(&[EXT, "battle", key, "stageId"]);
    }
    None
}

/// 写入回放并返回归属关卡；未知 battleId（凭证已过期/不属于本玩家）返回 None。
pub fn save_battle_replay(
    state: &mut PlayerState,
    battle_id: &str,
    replay: &str,
) -> Result<Option<String>, RuleError> {
    if replay.trim().is_empty() {
        return Err(RuleError::bad_request("无法保存空战斗录像"));
    }
    let Some(stage_id) = replay_stage_for_battle(state, battle_id) else {
        return Ok(None);
    };
    let pending = ext_get(state, &["battle", PENDING_BATTLE])
        .filter(|pending| pending["battleId"].as_str() == Some(battle_id));
    // 联锁和剿灭有独立的凭证/录像流程，不采用普通三星存档规则。
    if !crate::interlock::stage_belongs(&stage_id)
        && !stage_id.starts_with("camp_")
        && !pending.as_ref().is_some_and(|pending| {
            pending["settled"].as_i64() == Some(1)
                && pending["replaySaveEligible"].as_bool() == Some(true)
        })
    {
        return Ok(None);
    }
    if crate::interlock::stage_belongs(&stage_id)
        && !crate::interlock::save_replay_setup(state, &stage_id, battle_id)?
    {
        return Ok(None);
    }
    if act20side::stage_belongs(&stage_id) {
        let parts = ext_get(state, &["battle", PENDING_BATTLE]).and_then(|pending| {
            (pending["battleId"].as_str() == Some(battle_id)).then(|| pending["cartParts"].clone())
        });
        if let Some(parts) = parts.filter(Value::is_array) {
            ext_set(state, &["act20side", "replayParts", &stage_id], parts)?;
        }
    }
    write_replay(state, &stage_id, replay)?;
    if let Some(pending) = ext_get(state, &["battle", PENDING_BATTLE])
        .filter(|pending| pending.get("battleId").and_then(Value::as_str) == Some(battle_id))
    {
        crate::act12side::record_replay_charms(state, &stage_id, &pending)?;
        crate::act24side::record_replay(state, &stage_id, &pending)?;
    }
    if crate::act17side::is_stage(&stage_id) {
        let tech = [PENDING_BATTLE, LAST_BATTLE].into_iter().find_map(|key| {
            (state.get_str(&[EXT, "battle", key, "battleId"]).as_deref() == Some(battle_id))
                .then(|| ext_get(state, &["battle", key, "deepSea"]))
                .flatten()
                .and_then(|facts| facts.get("tech").cloned())
        });
        let path = &[EXT, "battle", "deepSeaReplayTech", stage_id.as_str()];
        if let Some(tech) = tech.filter(Value::is_array) {
            state.set_value(path, tech)?;
        } else {
            state.remove_value(path)?;
        }
    }
    Ok(Some(stage_id))
}

/// 读取回放（缺失/空 → 空串，与参考实现 `getBattleReplay` 缺省一致）。
pub fn load_battle_replay(state: &mut PlayerState, stage_id: &str) -> String {
    if state.get_i64(&[DUNGEON, "stages", stage_id, "hasBattleReplay"]) != Some(1) {
        return String::new();
    }
    state
        .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage_id])
        .filter(|replay| !replay.trim().is_empty())
        .unwrap_or_default()
}

/// WAL 重放：不查凭证，直接按已记录的 stageId 写回放。
pub fn save_battle_replay_replay(
    state: &mut PlayerState,
    stage_id: &str,
    replay: &str,
) -> Result<(), RuleError> {
    write_replay(state, stage_id, replay)
}

fn write_replay(state: &mut PlayerState, stage_id: &str, replay: &str) -> Result<(), RuleError> {
    state.set_value(
        &[EXT, "battle", BATTLE_REPLAYS, stage_id],
        Value::String(replay.to_string()),
    )?;
    // 官方字段：保存过回放的关卡在 dungeon.stages[id].hasBattleReplay 置 1（客户端据此显示「查看回放」）。
    // 只在关卡条目已存在时写（回放必然发生在一次战斗之后）。
    if state.get(&[DUNGEON, "stages", stage_id]).is_some() {
        state.set_value(&[DUNGEON, "stages", stage_id, "hasBattleReplay"], json!(1))?;
    }
    Ok(())
}
