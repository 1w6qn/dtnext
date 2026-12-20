//! 标准战斗开战与结算。开战时扣费，在 `dnExt.battle.pendingBattle` 保存凭证。
//! 结算用开战时的 loginTime 解密战报，保留 settled 标记防止重复发奖。
//!
//! 解锁链从本关向后扫描。主线推荐只沿唯一连续的 SlProgress 推进。
//! 历史活动允许过期后游玩，开放窗口只拦截尚未开放的关卡。
//! 掉落概率沿用社区参考实现，缺少官服样本，DisplayDetailRewards 也未提供数量。

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::report::report_fields;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::{DungeonStageField, PlayerState};
use serde_json::{json, Value};

use super::stage_progress;
pub(crate) use dtnext_rules_core::stage::stage_conditions_satisfied;
pub use dtnext_rules_core::stage::{paradox_meta, resolve_stage, UNLOCK_RANK_ENUM};
pub use dtnext_rules_core::squad::squad_char_stats;
use crate::act32side;
use crate::act3d0::battle as obsidian;
use crate::ext::{ext_get, ext_set, EXT};
use crate::grant::grant_rewards;
use dtnext_rules_core::item::grant_ap;
use crate::{GrantedItem, RuleError};

mod stage;
mod start;
mod replay;
pub use crate::activities::shared::stages::stage_not_open_yet;
pub(crate) use crate::activities::shared::stages::{
    resolve_player_stage_at, resolve_stage_at, stage_record_at,
};
use stage::stage_start_cond;
pub use start::{
    BattleStartOptions, MiniBattleStart, battle_start, campaign_battle_start,
    paradox_battle_start, six_star_battle_start,
};
pub(crate) use start::start_interlock;
use start::{ApMode, battle_fee, quest_start};
pub use replay::{BATTLE_REPLAYS, LAST_BATTLE, load_battle_replay, replay_stage_for_battle, save_battle_replay};

pub(crate) mod activity;
pub mod continuous;

mod policy;
pub use policy::battle_policy_diagnostics;
pub mod drop_patterns;
pub mod archive;
pub mod journey;


pub use obsidian::{BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry};

/// 关卡表（StageTable.Stages）。
pub use dtnext_rules_core::stage::{STAGE_TABLE, STAGES_CONTAINER};
/// ItemType 枚举名（StageDropInfo 的 Type 整数 → 类型名）。
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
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
pub use dtnext_rules_core::stage::STAGE_VALID_INFO_CONTAINER;
/// 玩家等级曲线（gamedata_const.PlayerExpMap / PlayerApMap）。
pub use dtnext_rules_core::character::{GAME_DATA_TABLE, GAME_DATA_CLASS};
pub use dtnext_rules_core::character::{PLAYER_EXP_MAP, PLAYER_AP_MAP};
/// 干员密录表（悖论模拟 mem_ 关卡不在 stage_table，只在这里收录）。
pub use dtnext_rules_core::tables::{HANDBOOK_TABLE, HANDBOOK_CLASS, HANDBOOK_STAGE_CONTAINER};
/// 手册解锁条件枚举名（`HandbookUnlockParam.UnlockType` → AWAKE / FAVOR / ...）。
pub use dtnext_rules_core::tables::DATA_UNLOCK_TYPE_ENUM;
/// 玩家存档分区；战斗凭证/回放等附加键落在服务端专用分区 `dnExt`（见 crate::ext）。
pub use dtnext_rules_core::stage::DUNGEON;
pub use dtnext_rules_core::ext::PENDING_BATTLE;
pub use dtnext_rules_core::item::{GOLD_ID, GOLD_TYPE};
pub const CAMPAIGN_DIAMOND_ID: &str = "4003";
pub const CAMPAIGN_DIAMOND_TYPE: &str = "DIAMOND_SHD";
pub use dtnext_rules_core::stage::{COMPLETE_STATE, FAIL_STATE, ParadoxMeta, StageDropEntry, StandardBattleStage};
pub(crate) use dtnext_rules_core::random::seeded_stage_drop;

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
    pub interlock: crate::multiplayer::interlock::TrialDrops,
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
    pub drop_coverage: Option<drop_patterns::DropCoverage>,
    /// 普通掉落（响应 rewards 的一部分）。
    pub drop_rewards: Vec<GrantedItem>,
    /// 特殊掉落（DropType SPECIAL 命中；响应 unusualRewards）。
    pub unusual_rewards: Vec<GrantedItem>,
    /// 额外掉落（DropType ADDITIONAL 命中；响应 additionalRewards）。
    pub additional_rewards: Vec<GrantedItem>,
    /// 家具掉落（Type=FURN 命中任意掉落池；响应 furnitureRewards）。
    pub furniture_rewards: Vec<GrantedItem>,
    pub rewards: Vec<GrantedItem>,
    pub favor_gain: i64,
    pub mainline_bp: bool,
    pub main_buff: bool,
    pub mainss: bool,
    pub kills: i64,
    pub campaign_gained: i64,
    pub campaign_fee_before: i64,
    pub campaign_fee_after: i64,
    pub campaign_kind: Option<i64>,
    /// 失败时上报的遭遇敌人键，供 dexNav 使用。
    pub enemies: Vec<String>,
    /// 失败结算是否推进了关卡状态。
    pub write_dex: bool,
    /// 结算信赖使用开战时的编队。
    pub squad: Value,
    pub medals: Vec<String>,
    pub equip_missions: Vec<crate::equipment_mission::EquipMissionAdvance>,
    /// 本次通关新解锁的关卡 id（响应 unlockStages）。
    pub unlock_stages: Vec<String>,
    pub carving_unlock: Option<String>,
    pub informant_unlock: Option<String>,
    pub firework_unlocks: crate::act38side::Unlocks,
    pub activity_push: Vec<Value>,
    pub newspaper_unlocks: crate::act55side::Unlocks,
    pub tarot: crate::act54side::Update,
    pub story_collection: bool,
    pub act45side_push: Vec<Value>,
    pub arkodc_push: Option<Value>,
    pub tuning_unlock: Option<String>,
    /// 六星关卡本次新获得的推演分数（0 = 非六星关/演习/未提高等级）。
    pub six_star_gain: i64,
    /// A simulation receipt has only its sandbox score, not normal battle rewards.
    pub six_star_extra: Option<Value>,
    /// 本场是否带助战干员（任务事件用；来自 battleStart 凭证）。
    pub assist_friend: bool,
    /// 本场是否代理作战（任务事件用；来自 battleStart 凭证）。
    pub is_replay: bool,
    /// 战报是否标记「自动代理被取消（手动接管）」（任务事件用）。
    pub auto_replay_cancelled: bool,
    /// 是否真的写了存档（false = 空壳/无写入）。
    pub changed: bool,
}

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

/// 掷一关的 dt2/3/4 掉落，返回（普通, 特殊, 额外, 家具）四组待发放奖励。
fn roll_stage_drops(
    stage: &StandardBattleStage,
    battle_id: &str,
    material_count: impl Fn(&str, u64) -> Option<i64>,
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
    for (index, entry) in stage.drop_entries.iter().enumerate() {
        let roll = seeded_stage_drop(battle_id, &stage.stage_id, index);
        let count = if entry.drop_type == 2 {
            material_count(&entry.item_id, roll)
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

/// 写一次战斗凭证（`dnExt.battle.pendingBattle`，只更新这个小子对象）。
fn write_pending_battle(state: &mut PlayerState, pending: &Value) -> Result<(), RuleError> {
    let notices = continuous::outstanding_notices(state)?;
    crate::system_push::enqueue_messages(state, notices)?;
    ext_set(state, &["battle", PENDING_BATTLE], pending.clone())?;
    Ok(())
}

/// 本次行动使用的六星词条：优先读开战凭证（客户端 `extra.sixStar.tags`），
/// 未在开战凭证中指定时使用存档中的 `tagSelected`。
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
    let Ok(slots) = dtnext_rules_core::squad::parse_slots(slots) else {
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
) -> Result<(), RuleError> {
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
    state.set_value(&path, value)?;
    Ok(())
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
            state.wallet_set(dtnext_state::WalletCurrency::Ap, *max_ap)?;
        }
    }
    state.set_i64(&["status", "level"], level)?;
    state.set_i64(&["status", "exp"], exp)?;
    Ok(())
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

/// 演习也可能把未通关关卡标为 FAIL；敌情以历次正式尝试的实际遭遇为准。
fn record_failed_encounters(
    state: &mut PlayerState,
    stage_id: &str,
    report: &Value,
) -> Result<Vec<String>, RuleError> {
    let Some(enemies) = report["battleData"]["stats"]["enemyList"].as_object() else {
        return Ok(Vec::new());
    };
    let mut recorded = match state.get(&["dexNav", "enemy", "stage", stage_id]) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(ids)) => ids,
        _ => return Ok(Vec::new()),
    };
    let known: BTreeSet<_> = recorded.iter().filter_map(Value::as_str).collect();
    let added: Vec<_> = enemies.keys()
        .filter(|id| !id.trim().is_empty() && !known.contains(id.as_str()))
        .cloned()
        .collect();
    if !added.is_empty() {
        recorded.extend(added.iter().cloned().map(Value::String));
        dtnext_rules_core::stage::write_dex_enemy(state, stage_id, recorded)?;
    }
    Ok(added)
}

/// 普通关卡解密战报并按开战凭证结算。活动条件还会读取请求附带的战斗统计。
pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    battle_finish_checked(state, package, now, false, None, None, &|login_time| {
        decode_finish_report(data, login_time)
    })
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
    battle_finish_checked(state, package, now, false, battle_data, drop_patterns, &|login_time| {
        decode_finish_report(data, login_time)
    })
}

/// 只允许剿灭凭证从剿灭结算，拒绝请求在副本中验证，不消费凭证或留下部分变更。
pub fn campaign_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    campaign_finish_with_decoder(state, package, now, &|login_time| {
        decode_finish_report(data, login_time)
    })
}

fn decode_finish_report(data: &str, login_time: i64) -> Result<Value, RuleError> {
    dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))
}

fn campaign_finish_with_decoder(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    decode: &dyn Fn(i64) -> Result<Value, RuleError>,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    let mut draft = state.fork();
    let outcome = battle_finish_checked(&mut draft, package, now, true, None, None, decode)?;
    if outcome.applied {
        // Also cover a battle that was already pending when the server was
        // updated. The result delta must not advertise an unavailable old log.
        if !outcome.is_practice {
            if let Some(stage_id) = outcome.stage_id.as_deref() {
                replay::clear_missing_replay_flag(&mut draft, stage_id)?;
            }
        }
        *state = draft;
    }
    Ok(outcome)
}

fn battle_finish_checked(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    campaign_entry: bool,
    battle_data: Option<&Value>,
    drop_patterns: Option<&drop_patterns::DropPatterns>,
    decode: &dyn Fn(i64) -> Result<Value, RuleError>,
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
        .unwrap_or_else(|| dtnext_rules_core::report::login_time_of(state));
    let mut report = decode(login_time)?;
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
    let campaign_kind = pending["campaignKind"].as_i64()
        .and_then(crate::campaign::CampaignStageKind::from_i64);
    let checks_origin = if campaign_entry {
        // 新剿灭凭证来自标准开战并有冻结的剿灭类别；老凭证保留原兼容路径。
        pending["entry"].as_str() == Some("standard") && campaign_kind.is_some()
    } else {
        matches!(pending["entry"].as_str(), Some("quest" | "standard"))
    };
    if checks_origin && archive::origin_matches(&pending["replayOrigin"], package) == Some(false) {
        return Err(RuleError::bad_request(
            "当前内容与开战版本不同，未结算或发奖。请恢复开战时的资源和自定义内容，再提交本场。",
        ));
    }
    if activity::requires_special_entry(package, &stage_id) {
        return Ok(empty);
    }
    let started_at = pending.get("ts").and_then(Value::as_i64).unwrap_or(now);
    let settlement_policy = policy::for_settlement(package, &pending, started_at)?;
    let Some(mut activities) = activity::Activities::from_pending(
        package, &pending, &stage_id, started_at, now,
    ) else {
        return Ok(empty);
    };
    let kills = activities.merge_report(&stage_id, &mut report, battle_data, kills);
    let Some(mut stage) = activities.resolve_stage(&stage_id) else {
        return Ok(empty);
    };
    // New simulation receipts are deliberately not practice and bypass ordinary settlement.
    // Historical receipts without this marker retain their existing settlement policy.
    if pending["sixStarSimulation"].as_bool() == Some(true) {
        if !(1..=COMPLETE_STATE).contains(&complete_state) || campaign_entry {
            return Ok(empty);
        }
        let selected = six_star_selected_tags(state, &pending, &stage_id);
        let Some(extra) = crate::six_star::simulation_score(state, package, &stage_id, complete_state, &selected)? else {
            return Ok(empty);
        };
        ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
        return Ok(StandardBattleFinishOutcome {
            applied: true,
            changed: true,
            result: 0,
            stage_id: Some(stage_id),
            complete_state,
            six_star_extra: Some(extra),
            ..Default::default()
        });
    }
    if activities.restore_retro_stage(&stage_id, &mut stage).is_none() {
        return Ok(empty);
    }
    if stage.is_campaign() != campaign_entry || !(1..=COMPLETE_STATE).contains(&complete_state) {
        return Ok(empty);
    }
    if let Some(outcome) = activities.finish_escort(state, &stage_id, complete_state, &report)? {
        return Ok(outcome);
    }
    let campaign_gain = if campaign_entry {
        let kind = campaign_kind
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
    if !is_practice {
        activities.configure_trial(&mut stage, complete_state, &report)?;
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
        if !continuous::debit_ap(state, Some(package), now, deferred)? {
            return Err(RuleError::bad_request("剩余理智不足以结算本场连续代理"));
        }
        if pending["continuousApShield"].as_bool() == Some(true) {
            state.set_dungeon_stage(&stage.stage_id, DungeonStageField::NoCostCount, 1)?;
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
        // 代理接管标志也可单独随请求统计送达；续战、录像和多倍结算必须使用同一个判定。
        || ((multiple.is_some() || (is_replay && pending["entry"].as_str() == Some("quest")))
            && battle_data.and_then(|data| data.get("stats"))
                .is_some_and(|stats| continuous::flag(stats, "autoReplayCancelled")));
    let runs = multiple
        .filter(|_| complete_state == COMPLETE_STATE && !auto_replay_cancelled)
        .unwrap_or(1);
    let total_won_ap = ap_charged
        .checked_mul(runs)
        .ok_or_else(|| RuleError::internal("代理指挥+理智总额溢出"))?;
    if multiple.is_some() && complete_state >= 2 && !continuous::debit_ap(state, Some(package), now, total_won_ap)? {
        return Err(RuleError::bad_request("剩余理智不足以结算代理指挥+"));
    }
    ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
    if pending["entry"].as_str() == Some("quest") {
        let eligible = complete_state == COMPLETE_STATE
            && !assist_friend
            && !is_practice
            && multiple.is_none()
            && (!is_replay || auto_replay_cancelled)
            && activities.can_replay(&stage.stage_id);
        ext_set(state, &["battle", PENDING_BATTLE, "replaySaveEligible"], json!(eligible))?;
    }
    let mut outcome = StandardBattleFinishOutcome {
        applied: true,
        result: 0,
        stage_id: Some(stage.stage_id.clone()),
        mainss: activities.mainss(),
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
        let mut entry = state.dungeon_stage_entry_with_defaults(&stage.stage_id);
        let state_before = entry.get(DungeonStageField::State).unwrap_or(0);
        if state_before == 0 {
            entry.set(DungeonStageField::State, FAIL_STATE);
            outcome.state_after = FAIL_STATE;
        } else {
            outcome.state_after = state_before;
        }
        outcome.changed = true;
        state.put_dungeon_stage_entry(entry)?;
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
    let victory_state = complete_state.clamp(1, COMPLETE_STATE);
    let mut activity = activities.battle(&stage, &report, &battle_id, victory_state);
    activity.record_encounters(state, &mut outcome)?;
    // —— 失败：state 0 → 1、记录遭遇敌人、按 noCostCnt/ApFailReturn 返还理智 ——
    if complete_state == FAIL_STATE && !campaign_entry {
        let mut refund = activity.failure_refund(
            settlement_policy.full_failure_refund && !continuous,
            ap_charged,
            multiple.is_some() || continuous,
        );
        {
            let mut entry = state.dungeon_stage_entry_with_defaults(&stage.stage_id);
            let state_before = entry.get(DungeonStageField::State).unwrap_or(0);
            if state_before == 0 {
                entry.set(DungeonStageField::State, FAIL_STATE);
                outcome.state_after = FAIL_STATE;
            } else {
                outcome.state_after = state_before;
            }
            let no_cost = entry.get(DungeonStageField::NoCostCount).unwrap_or(0);
            if no_cost > 0 && !continuous && multiple.is_none() {
                refund = stage.ap_cost;
                let next = no_cost - 1;
                entry.set(DungeonStageField::NoCostCount, next);
                outcome.no_cost_cnt = Some(next);
            }
            state.put_dungeon_stage_entry(entry)?;
        }
        if outcome.state_after == FAIL_STATE {
            outcome.enemies = record_failed_encounters(state, &stage.stage_id, &report)?;
            outcome.write_dex = !outcome.enemies.is_empty();
        }
        let refund = refund.max(0).min(ap_charged);
        outcome.ap_fail_return = refund + multiple.map_or(0, |count| (count - 1) * ap_charged);
        outcome.changed = true;
        if refund > 0 && !continuous && multiple.is_none() {
            dtnext_rules_core::item::refund_ap(state, Some(package), now, refund)?;
        }
        // 多倍代理的回包还包含未打场次的费用，只有本场的净消耗可计入任务。
        let ap_spent = ap_charged - refund;
        crate::mission_progress::on_cost_ap(state, package, ap_spent)?;
        crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap_spent)?;
        crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
            stage_id: &stage.stage_id,
            started_at,
            ap_spent,
            rank: complete_state,
            kills,
            campaign: false,
            squad: &squad,
        })?;
        activity.on_failure(state, &mut outcome)?;
        return Ok(outcome);
    }
    let (exp_scale, gold_scale) = match victory_state {
        COMPLETE_STATE => (1.2, 1.2),
        2 => (1.0, 1.0),
        _ => (0.0, 0.0),
    };
    let mut rewards = activity.prepare_rewards(ap_charged);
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
        if outcome.ap_fail_return > 0 { grant_ap(state, Some(package), now, outcome.ap_fail_return)?; }
    }
    activity.before_progress(state, &mut outcome, &mut rewards)?;
    let state_before = {
        let mut entry = state.dungeon_stage_entry_with_defaults(&stage.stage_id);
        let state_before = entry.get(DungeonStageField::State).unwrap_or(0);
        let first_clear = state_before != COMPLETE_STATE && victory_state == COMPLETE_STATE;
        outcome.first_clear = first_clear;
        // 已 COMPLETE 的关卡不再回退（重复通关只更新通关次数，不改档位）。
        let state_after = if state_before != COMPLETE_STATE {
            victory_state
        } else {
            state_before
        };
        outcome.state_after = state_after;
        entry.set(DungeonStageField::State, state_after);
        // 通关次数只按合法档位（PASS=2 / COMPLETE=3）累加；非法 completeState 不推进任何计数。
        if complete_state == 2 || complete_state == COMPLETE_STATE {
            let times = entry.get(DungeonStageField::CompleteTimes).unwrap_or(0).saturating_add(runs);
            entry.set(DungeonStageField::CompleteTimes, times);
            outcome.complete_times_delta = runs;
        }
        state.put_dungeon_stage_entry(entry)?;
        state_before
    };
    let first_pass = state_before < 2
        && matches!(complete_state, 2 | COMPLETE_STATE)
        && !campaign_entry
        && !is_practice
        && !is_replay;
    if first_pass {
        crate::construction::initialize_first_base(state, package, &stage.stage_id, now)?;
        crate::open_server::v3::on_resource_stage_clear(state, package, &stage.stage_id, now)?;
    }
    activity.record_progress(state, &mut outcome, state_before)?;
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
        activity.before_unlock(state, &mut outcome)?;
        outcome.unlock_stages =
            stage_progress::on_stage_clear(state, package, &stage.stage_id, victory_state, now)?;
        activity.after_unlock(state, &mut outcome, state_before)?;
    }
    outcome.changed = true;
    if outcome.gold_gain > 0 {
        dtnext_rules_core::item::grant(state, Some(package), now, GOLD_ID, GOLD_TYPE, outcome.gold_gain)?;
        outcome.rewards.push(GrantedItem {
            id: GOLD_ID.to_string(),
            count: outcome.gold_gain,
            ty: GOLD_TYPE.to_string(),
        });
    }
    grant_player_exp(state, Some(package), outcome.exp_gain)?;
    activity.grant_rewards(state, &mut outcome, &mut rewards, total_won_ap, runs, drop_patterns)?;
    // 此时剿灭和联锁竞赛的退款已确定，代理指挥+只计实际结算场次。
    let ap_spent = total_won_ap.saturating_sub(outcome.ap_fail_return);
    // 「未许之地」起，信赖按净消耗理智发放，不再按通关星级选静态配置。
    outcome.favor_gain = if settlement_policy.net_ap_favor {
        ap_spent
    } else if let Some((_, gain)) = &campaign_gain {
        gain.favor
    } else {
        match victory_state {
            COMPLETE_STATE => stage.complete_favor.max(0),
            2 => stage.pass_favor.max(0),
            _ => 0,
        }.saturating_mul(runs)
    };
    activity.apply_favor(state, &mut outcome, &rewards)?;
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
            write_paradox_addon(state, now, &meta, complete_state)?;
        }
    }
    activity.record_ap(state, &mut outcome, ap_spent)?;
    crate::mission_progress::on_cost_ap(state, package, ap_spent)?;
    crate::backflow::advance(state, package, now, crate::backflow::Progress::Ap, ap_spent)?;
    crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
        stage_id: &stage.stage_id,
        started_at,
        ap_spent,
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
        crate::mission::mission_only::record_battle(state, package, now, ap_spent, kills)?;
        crate::mission::on_newcomer_unlock(state, package, &stage.stage_id, now)?;
        let enemy_stats = report.pointer("/battleData/stats/enemyStats")
            .filter(|rows| rows.is_array())
            .or_else(|| battle_data?.pointer("/stats/enemyStats"))
            .unwrap_or(&Value::Null);
        crate::mission::on_battle_finish_with_enemy_stats(
            state,
            package,
            now,
            &mission_ctx,
            enemy_stats,
        )?;
        // 本场消耗和战报结算后再开放特勤周任务，从下一场开始累计。
        if first_pass {
            crate::mission_progress::on_special_board_stage_clear(state, package, &stage.stage_id, now)?;
        }
    }
    activity.after_grant(state, &mut outcome, &mission_ctx)?;
    if complete_state >= 2 {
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
    activity.finish(state, &stage_id, &outcome)?;
    if let Some(count) = multiple {
        outcome.ap_fail_return += (count - runs) * ap_charged;
    }
    Ok(outcome)
}

#[cfg(test)]
mod campaign_origin_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from the CN 2.8.01 release"]
    fn campaign_manual_entry_and_settlement_correct_orphaned_replay_flags() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("set DTNEXT_REGRESSION_PACKAGE");
        let package = Package::open(&path).expect("open same-version resource tables");
        const STAGE: &str = "camp_r_34";
        const NOW: i64 = 1_797_740_000;
        const BATTLE: &str = "campaign-replay-flag-regression";
        const FLAG: DungeonStageField = DungeonStageField::HasBattleReplay;
        let fixture = |old_replay: Option<&str>| {
            let mut state = PlayerState::from_save_str(&json!({
                "status":{"ap":135,"maxAp":135,"lastApAddTime":NOW,"level":1,"exp":0,
                    "gold":0,"diamondShard":0,"registerTs":NOW-86_400},
                "dungeon":{"stages":{"main_01-05":{"state":3},"main_02-08":{"state":3},
                    (STAGE):{"state":2,"completeTimes":1,"hasBattleReplay":1}}},
                "troop":{"chars":{"1":{"charId":"char_002_amiya","level":1,"evolvePhase":0,"favorPoint":0}}}
            }).to_string()).unwrap();
            if let Some(old) = old_replay {
                ext_set(&mut state, &["battle", BATTLE_REPLAYS, STAGE], json!(old)).unwrap();
            }
            state.take_delta_json();
            state
        };
        let squad = json!({"slots":[{"charInstId":1,"skillIndex":0}]});
        let start = |state: &mut PlayerState| {
            campaign_battle_start(
                state, Some(&package), NOW, STAGE, &BattleStartOptions::default(), &squad, BATTLE,
            ).unwrap()
        };
        let finish = |state: &mut PlayerState, id| {
            campaign_finish_with_decoder(state, Some(&package), NOW + 60, &|_| {
                Ok(json!({"battleId":id,"completeState":2,"killCnt":400}))
            }).unwrap()
        };
        let expect_correction = |state: &mut PlayerState| {
            assert_eq!(state.dungeon_stage(STAGE, FLAG), Some(0));
            assert!(load_battle_replay(state, STAGE).is_empty());
            let delta: Value = serde_json::from_str(&state.take_delta_json().unwrap()).unwrap();
            assert_eq!(delta["playerDataDelta"]["modified"][DUNGEON]["stages"][STAGE]["hasBattleReplay"], 0);
        };

        let mut missing = fixture(None);
        assert_eq!(start(&mut missing).result, 0);
        expect_correction(&mut missing);

        // Reproduce an older in-flight battle carrying a dangling old-log flag.
        missing.set_dungeon_stage(STAGE, FLAG, 1).unwrap();
        missing.take_delta_json();
        let rejected = finish(&mut missing, "not-this-battle");
        assert!(!rejected.applied);
        assert_eq!(missing.dungeon_stage(STAGE, FLAG), Some(1));
        assert!(missing.take_delta_json().is_none());
        let settled = finish(&mut missing, BATTLE);
        assert!(settled.applied && settled.complete_state == 2);
        expect_correction(&mut missing);

        // A nonempty prior record stays advertised and is not overwritten.
        // This opaque fixture is never submitted as a replay or used to fight.
        let mut existing = fixture(Some("old-record-fixture"));
        assert_eq!(start(&mut existing).result, 0);
        assert_eq!(existing.dungeon_stage(STAGE, FLAG), Some(1));
        assert!(finish(&mut existing, BATTLE).applied);
        assert_eq!(existing.dungeon_stage(STAGE, FLAG), Some(1));
        assert_eq!(load_battle_replay(&mut existing, STAGE), "old-record-fixture");
    }

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from the CN 2.8.01 release"]
    fn campaign_settlement_preserves_pending_on_version_conflict() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("set DTNEXT_REGRESSION_PACKAGE");
        let package = Package::open(&path).expect("open read-only resource tables");
        let mut other = Package::open(&path).expect("open same tables with a synthetic conflicting identity");
        other.content_hash = "f".repeat(64);
        assert_ne!(package.content_hash, other.content_hash);

        const STAGE: &str = "camp_01";
        const BATTLE: &str = "campaign-origin-regression";
        const NOW: i64 = 1_796_400_000;
        let seed = json!({
            "status":{"ap":135,"maxAp":135,"lastApAddTime":NOW,"level":1,"exp":0,"gold":0,
                "diamondShard":0,"registerTs":NOW-86_400},
            "dungeon":{"stages":{"main_01-05":{"state":3}}},
            "troop":{"chars":{"1":{"charId":"char_002_amiya","level":1,"evolvePhase":0,"favorPoint":0}}}
        });
        let mut state = PlayerState::from_save_str(&seed.to_string()).unwrap();
        let squad = json!({"slots":[{"charInstId":1,"skillIndex":0}]});
        let start = campaign_battle_start(
            &mut state, Some(&package), NOW, STAGE, &BattleStartOptions::default(), &squad, BATTLE,
        ).unwrap();
        assert_eq!(start.result, 0, "{start:?}");

        let path = &["battle", PENDING_BATTLE];
        let pending = ext_get(&mut state, path).expect("campaign start wrote pending");
        assert_eq!(pending["entry"], "standard");
        assert_eq!(pending["campaignKind"], 1);
        assert_eq!(archive::origin_matches(&pending["replayOrigin"], &package), Some(true));
        assert_eq!(archive::origin_matches(&pending["replayOrigin"], &other), Some(false));

        // Reopen the synthetic in-memory snapshot and exercise the internal decoded-report path.
        let parts = state.snapshot_partitions(true);
        let mut reopened = PlayerState::from_parts(parts.clone()).unwrap();
        let baseline = reopened.snapshot_partitions(true);
        let finish = |state: &mut PlayerState, package: &Package| {
            campaign_finish_with_decoder(state, Some(package), NOW + 60, &|_| {
                Ok(json!({"battleId":BATTLE,"completeState":2,"killCnt":100}))
            })
        };
        let error = finish(&mut reopened, &other).expect_err("known conflicting version must fail");
        assert_eq!(error.status(), 400);
        assert!(error.message().contains("开战版本不同"));
        assert_eq!(reopened.snapshot_partitions(true), baseline, "no balance or progress writes");
        assert_eq!(ext_get(&mut reopened, path), Some(pending.clone()));

        let settled = finish(&mut reopened, &package).expect("restore the original package to settle");
        assert!(settled.applied && settled.campaign && settled.result == 0, "{settled:?}");
        assert!(settled.campaign_gained > 0, "{settled:?}");
        let after = reopened.snapshot_partitions(true);
        let duplicate = finish(&mut reopened, &package).unwrap();
        assert!(!duplicate.applied, "{duplicate:?}");
        assert_eq!(reopened.snapshot_partitions(true), after, "no duplicate rewards");

        let mut legacy = PlayerState::from_parts(parts).unwrap();
        crate::ext::ext_remove(&mut legacy, &["battle", PENDING_BATTLE, "replayOrigin"]).unwrap();
        assert!(finish(&mut legacy, &other).unwrap().applied, "unknown old origin stays compatible");
    }
}
