//! /mission/* —— 任务确认、任务组奖励、周期点奖励兑换，以及任务进度引擎。
//!
//! 语义对齐依据：内容包 `mission_table`（权威）+ 真实官服存档（形状对拍）+
//! 参考实现（D:/develop/ref/LocalArknights MissionHelper、DoctoratePy / opendoctoratepy 的
//! per-template handler、DoctorateTs mission/logic.ts + templates/*，只作线索，冲突处以数据为准）。
//!
//! - 任务表 Missions 的 Type 决定存档桶（MAIN/DAILY/WEEKLY/SUB/GUIDE/RETRO/...），
//!   state：1=未解锁 2=进行中 3=已领取（state=2、条件满足且 `progress` 全满才可领取；
//!   真实档已领取条目存在 value>target 的超额样本，领取与回算都不得把 value 拉小）；
//! - 目标位（`progress[0].target`）按模板参数位取值（[`target_of`]），不是「恒 1」也不是
//!   「最大正整数」：内容包 1208 条任务 + 真实档 477 条节点全量对拍 0 差异；
//! - 进度引擎有两种来源：
//!   1) 事件推进：关卡通关、击杀、消耗理智、购买、制造、送线索等由调用方 add_progress
//!      / on_* 增量推进（官方事件累加不夹到 target）；
//!   2) 状态回算：CompleteMainStage / CompleteAnyStage / HasChar / HasRoom / CharIntimacy
//!      等可从玩家存档直接算出的模板，在 refresh 时重算（参考实现 evaluateValue 同源）；
//! - 领取：state=2 + 前置/关卡条件通过 + progress 全满 → state=3、发任务奖励；DAILY/WEEKLY 额外累加
//!   PeriodicalPoint 并按当期档位自动兑换里程碑奖励；之后按 PreMissionIds 解锁所有后继，
//!   主线因无显式前置而保留编号顺序；激活时保留进度并立即回算；
//! - 解锁链：PreMissionIds 全部已领取 + `UnlockCondition=StageCondition`（内容包 1208 条里
//!   只有这一种枚举值，59 条）按关卡 state 判定；关卡通关后补扫 state=1 的链中任务（否则
//!   前置领取时条件未满足的任务会永久卡在未解锁）；
//! - 播种：SUB 新手组按 missionGroup 初始化；SPECIAL_OPERATOR / SPECIAL_OPERATOR_WEEKLY
//!   按「玩家是否拥有对应特勤干员 + 任务板解锁」播种（真实官服档两个特勤干员都没有、
//!   也确实没有这两个桶，官方不是登录无条件播种）；活动规则按各自的入口初始化 ACTIVITY 任务；
//! - 每日/每周刷新（本地 04:00 边界，锚是官方 `status.lastRefreshTs`，对齐参考实现 refreshTime）：
//!   跨天整桶重建 DAILY 为当前周期的任务组、跨周整桶重建 WEEKLY（全部 WEEKLY 类型任务）
//!   与 SPECIAL_OPERATOR_WEEKLY（当前生效组），同时清零点数并把里程碑档位整表替换为
//!   当期奖励组的档位（旧期 id 不保留，真实档同形），并把 lastRefreshTs 推进到 now（跨天时）；
//!   lastOnlineTs / pushFlags.status 只在新会话（登录）时推进（官服实测同一会话内不变）。
//! - 未实现的 template 不做回算（保持存档原值），由后续切片的触发点补推进。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};

#[path = "mission_rewards_v2.rs"]
mod mission_rewards_v2;
mod act3d0_daily;
mod act5d0;
mod guide_v3;
mod halfidle;
mod act11d0;
mod act9d0;
mod default_activity;
mod act19side;
mod act24side;
mod act27side;
mod act20side;
mod act21side;
mod act25side;
mod act29side;
mod act32side;
mod act36side;
mod act38side;
mod act42side;
mod act44side;
mod act45side;
mod act46side;
mod act53side;
mod act54side;
mod act55side;
pub mod main_buff;
mod mainss;
pub mod mission_only;
pub mod collection;
mod boss_rush;
pub(crate) mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;
pub(crate) mod interlock;

pub(crate) use act5d0::record_act5d0_battle;
pub use act5d0::refresh_act5d0;
pub(crate) use act11d0::{record_wolumonde_battle, WolumondeBattle};
pub use act9d0::{record_act9d0_battle, refresh_act9d0_missions};
pub use default_activity::refresh as refresh_default_activity_missions;
pub(crate) use default_activity::record_battle as record_default_activity_battle;
pub(crate) use act24side::{record_act24side_battle, refresh_act24side_missions};
pub(crate) use act27side::{record_act27side_battle, refresh_act27side_missions, Act27sideBattle};
pub use act11d0::{
    refresh_wolumonde, restore_wolumonde_progress,
};
pub(crate) use act19side::{record_act19side_battle, refresh_act19side_missions};
pub(crate) use act20side::{
    record_act20side, record_act20side_battle, refresh_act20side, Act20sideBattle, Act20sideEvent,
};
pub use act20side::restore_act20side_progress;
pub(crate) use act21side::{record_siracusano_battle, SiracusanoBattle};
pub use act21side::refresh_siracusano;
pub(crate) use act25side::record_lone_trail_battle;
pub use act25side::refresh_lone_trail;
pub(crate) use act29side::{
    act29side_reward_edition, record_act29side_battle, refresh_act29side_missions,
    refresh_tuning_missions, saved_tuning_completions,
};
pub(crate) use act32side::record_act32side_battle;
pub use act32side::refresh_act32side_missions;
pub(crate) use act36side::{record_act36side_clear, refresh_act36side_missions};
pub(crate) use act38side::record_firework_battle;
pub use act38side::refresh_firework_missions;
pub(crate) use act42side::{record_gunsmith_battle, refresh_gunsmith_missions};
pub(crate) use act44side::record_informant_battle;
pub use act44side::refresh_informant;
pub(crate) use act45side::record_act45side_battle;
pub use act45side::refresh_act45side_missions;
pub(crate) use act46side::{record_act46side_battle, refresh_act46side_missions};
pub(crate) use act53side::refresh as refresh_arkodc_missions;
pub(crate) use act54side::refresh_act54side_missions;
pub(crate) use act55side::advance_act55side_missions;
pub use act55side::refresh_act55side_missions;
pub(crate) use boss_rush::{refresh_boss_rush_missions, record_boss_rush_battle, BossRushBattleMissionCtx};
pub(crate) use halfidle::refresh as refresh_halfidle_missions;
pub(crate) use multiplay_v3::{
    multiplay_v3_medal_progress, record_multiplay_v3_battle, refresh_multiplay_v3_missions,
};
pub(crate) use multiplay_verify2::{
    multiplay_verify2_medal_progress, refresh_multiplay_verify2_missions,
};
pub(crate) use mainss::advance_mainss_missions;
pub(crate) use mainss::refresh_mainss_permanent_missions;
pub use mainss::refresh_mainss_missions;

pub enum ActivityClaim<'a> {
    Single(&'a str),
    List(&'a [String]),
    Group(&'a str),
}

pub fn confirm_activity_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    match activity_id {
        crate::default_activity::ID => default_activity::confirm(state, pkg, now, claim),
        mission_only::ID => mission_only::confirm(state, pkg, now, claim),
        main_buff::ID => main_buff::claim(state, pkg, now, claim),
        crate::act5d0::ORIGINAL | crate::act5d0::RERUN => {
            act5d0::confirm(state, pkg, now, activity_id, claim)
        }
        crate::interlock::ID => interlock::claim(state, pkg, now, claim),
        crate::multiplay::ID => multiplay::claim(state, pkg, now, claim),
        crate::act11d0::ORIGINAL | crate::act11d0::RERUN => {
            act11d0::confirm_wolumonde_missions(state, pkg, now, activity_id, claim)
        }
        id if act19side::is_edition(id) => act19side::confirm_missions(state, pkg, now, id, claim),
        crate::act21side::ORIGINAL | crate::act21side::RERUN => {
            act21side::confirm_siracusano_missions(state, pkg, now, activity_id, claim)
        }
        id if act25side::is_edition(id) => {
            act25side::confirm_lone_trail_missions(state, pkg, now, id, claim)
        }
        id if act24side::is_edition(id) => {
            act24side::confirm_act24side_missions(state, pkg, now, id, claim)
        }
        crate::act27side::ORIGINAL | crate::act27side::RERUN => {
            act27side::confirm(state, pkg, now, activity_id, claim)
        }
        id if act29side::is_edition(id) => act29side::confirm_missions(state, pkg, now, id, claim),
        crate::act32side::ID => act32side::confirm_missions(state, pkg, now, claim),
        crate::act36side::ID => act36side::confirm_missions(state, pkg, now, claim),
        crate::act38side::ORIGINAL | crate::act38side::RERUN => {
            act38side::confirm_firework_missions(state, pkg, now, activity_id, claim)
        }
        crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN => {
            act42side::confirm_gunsmith_missions(state, pkg, now, activity_id, claim)
        }
        id if act44side::is_edition(id) => {
            act44side::confirm_informant_missions(state, pkg, now, id, claim)
        }
        crate::act45side::ID => act45side::confirm(state, pkg, now, claim),
        id if crate::autochess::data::is_legacy_activity(id) => {
            crate::autochess::confirm_legacy_missions(state, pkg, id, now, claim)
        }
        crate::autochess_verify1::ID => crate::autochess_verify1::progression::confirm_missions(state, pkg, now, claim),
        crate::halfidle::ID => halfidle::confirm(state, pkg, now, claim),
        crate::act46side::ORIGINAL | crate::act46side::RERUN => {
            act46side::confirm(state, pkg, now, activity_id, claim)
        }
        crate::arkodc::ACTIVITY_ID => act53side::confirm(state, pkg, now, claim),
        crate::act54side::ID => act54side::confirm(state, pkg, now, claim),
        crate::act55side::ID => act55side::confirm(state, pkg, now, claim),
        crate::mainline_bp::ID => crate::mainline_bp::claim_missions(state, pkg, now, claim),
        id if crate::mainss::is_activity(pkg, id) => mainss::confirm(state, pkg, now, id, claim),
        id if collection::is_activity(pkg, id) => collection::confirm(state, pkg, now, id, claim),
        id if crate::boss_rush::is_activity(pkg, id) => boss_rush::confirm(state, pkg, now, id, claim),
        id if crate::act9d0::is_activity(pkg, id) => act9d0::confirm(state, pkg, now, id, claim),
        id if crate::multiplay_v3::is_activity(pkg, id) => {
            multiplay_v3::confirm(state, pkg, now, id, claim)
        }
        crate::multiplay_verify2::ID => multiplay_verify2::confirm(state, pkg, now, claim),
        _ => Ok(MissionOutcome::default()),
    }
}

fn activity_claim_ids<'a>(
    activity_id: &str,
    claim: ActivityClaim<'a>,
    group: &'a GroupDef,
    one: &'a mut [String; 1],
) -> &'a [String] {
    match claim {
        ActivityClaim::Single(id) => {
            one[0] = id.to_owned();
            one
        }
        ActivityClaim::List(ids) => ids,
        ActivityClaim::Group(id) if id == activity_id => &group.mission_ids,
        ActivityClaim::Group(_) => &[],
    }
}

const MISSION_TABLE: &str = "mission_table";
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_MISSION_FIELD: &str = "MissionData";
const SPECIAL_OPERATOR_TABLE: &str = "special_operator_table";
const SPECIAL_OPERATOR_CLASS: &str = "clz_Torappu_SpecialOperatorTable";
const SPECIAL_OPERATOR_MISSION_FIELD: &str = "NodeUnlockMissionData";
/// 枢纽活动（ARK_HUB）任务奖励的枢纽币 id：领取时同步累加枢纽币与对应商店币。
const ARKHUB_MISSION_COIN_ITEM: &str = "act1arkhub_token_seal";
/// 活动任务的存档桶名（客户端 MissionType.ACTIVITY）。
const ACTIVITY_MISSION_TYPE: &str = "ACTIVITY";
const DEEPSEA_ORIGINAL: &str = "act17side";
const DEEPSEA_RERUN: &str = "act17sre";
const DEEPSEA_RETRO: &str = "permanent_sub_4_Stultifera_Navis";
const DEEPSEA_COMPASS: &str = "act17side_token_compass";
/// 特勤干员任务桶名。
const SPECIAL_OPERATOR_MISSION_TYPE: &str = "SPECIAL_OPERATOR";
const MISSION_TYPE_ENUM: &str = "enum__Torappu_MissionType";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTER_CONTAINER: &str = "Characters";
const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";
const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 干员职业枚举：`character_table.Characters[].Profession` 是 int 枚举（实测 Amiya=32=CASTER），
/// 不是字符串（旧实现读 str 恒空 ⇒ 带职业筛选的 HasChar 任务永远无法完成）。
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";
const FAVOR_TABLE: &str = "favor_table";
const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";
const DEFAULT_MAX_FAVOR: i64 = 25570;

pub const MISSION_STATE_LOCKED: i64 = 1;
pub const MISSION_STATE_ACTIVE: i64 = 2;
pub const MISSION_STATE_CLAIMED: i64 = 3;

/// 每日 04:00（UTC+8 语义，按秒偏移折算）重置边界。
const DAILY_RESET_OFFSET_SECS: i64 = 4 * 3600;
/// 新手任务组（SUB 桶为空时初始化）。
const NEWBIE_SUB_GROUP: &str = "sub_g_1";
/// 普通周任务桶名（MissionType 枚举名）。
const WEEKLY_MISSION_TYPE: &str = "WEEKLY";
/// 特勤干员周任务桶名（独立于 MissionGroups 周期组，来自 SoCharMissionGroupInfo）。
const SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE: &str = "SPECIAL_OPERATOR_WEEKLY";
/// 官方周期锚：`status.lastRefreshTs`（秒）。参考实现 refreshTime 以它为日/周/月刷新基准。
const LAST_REFRESH_PATH: [&str; 2] = ["status", "lastRefreshTs"];
/// 在线时间戳：社交名片用它显示「最后在线」。官服实测只在登录时写（同一会话连续同步不变），
/// 参考实现 timerefresh.lua:155-205 则每次刷新都写；本仓只在同步的新会话判定中更新。
const LAST_ONLINE_PATH: [&str; 2] = ["status", "lastOnlineTs"];
/// 客户端战斗加密 key 字段：官服存档里恒等于 lastOnlineTs（登录时刻），会话内同步不推进。
const PUSH_FLAGS_STATUS_PATH: [&str; 2] = ["pushFlags", "status"];
/// 新会话判定阈值（秒）：距上次 lastOnlineTs 超过该值视为重新登录。
/// 官服实测 10s 间隔连续 36 次同步零变化、隔夜重登必变，阈值落在 10s~15h 之间；
/// 参考实现注释提到 60s 刷新节流，取 60s 既不会在同一次在线会话内误写，也能覆盖重登。
const SESSION_GAP_SECONDS: i64 = 60;

/// 任务定义（领取与进度引擎所需的全部字段）。
#[derive(Debug, Clone, Default)]
pub struct MissionDef {
    pub id: String,
    pub ty: String,
    pub template: String,
    pub template_type: String,
    pub param: Vec<String>,
    pub pre_mission_ids: Vec<String>,
    pub unlock_condition: String,
    pub unlock_param: Vec<String>,
    pub mission_group: String,
    pub periodical_point: i64,
    pub have_sub_mission_to_unlock: bool,
    pub count_end_ts: i64,
    pub rewards: Vec<RewardBundle>,
}

/// 任务组定义。
#[derive(Debug, Clone, Default)]
pub struct GroupDef {
    pub ty: String,
    pub pre_mission_group: String,
    pub mission_ids: Vec<String>,
    pub rewards: Vec<RewardBundle>,
    pub start_ts: i64,
    pub end_ts: i64,
}

/// 周期奖励定义（PeriodicalRewards 与 WeeklyRewards 合并视图）。
#[derive(Debug, Clone, Default)]
pub struct PeriodRewardDef {
    pub is_weekly: bool,
    pub id: String,
    pub cost: i64,
    pub group_id: String,
    pub begin: i64,
    pub end: i64,
    pub rewards: Vec<RewardBundle>,
}

/// 一次领取操作的结果。
#[derive(Debug, Clone, Default)]
pub struct MissionOutcome {
    pub items: Vec<GrantedItem>,
    /// TemplateActivityConfirmMissionResponse.items（RewardItemModel），逐次保留 CHAR 的真实结果。
    pub reward_items: Vec<Value>,
    /// ConfirmMissionGroupResponse.items（MissionGroupRewards），保留实际干员获取结果。
    pub group_rewards: Vec<Value>,
    pub changed: bool,
}

/// 同一次实际发货同时生成 ItemBundle 汇总与 RewardItemModel 明细。
/// CHAR 的每次获取有独立 charGet，不先走通用发货再补造结果，也不合并丢掉重复获取明细。
fn grant_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    rewards: &[RewardBundle],
    out: &mut MissionOutcome,
    source_type: &str,
    v2: bool,
) -> Result<(), RuleError> {
    let granted = if v2 {
        mission_rewards_v2::grant_rewards(state, pkg, now, rewards, source_type)?
    } else {
        crate::grant::grant_rewards_with_chars(state, pkg, now, rewards)?
    };
    if v2 {
        collection::claim_automatic_milestones(state, pkg, now, &granted.items, out)?;
    }
    merge_items(&mut out.items, granted.items);
    out.reward_items.extend(granted.reward_items);
    Ok(())
}

fn enum_name(pkg: &Package, enum_name: &str, value: i64) -> String {
    pkg.enum_name(enum_name, value)
        .unwrap_or("NONE")
        .to_string()
}

fn str_list(rec: &Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = rec.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}

fn rewards_of(pkg: &Package, rec: &Record<'_>) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    let Some(list) = rec.list("Rewards") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(item) = list.table(i) else { continue };
        let item_type = enum_name(pkg, ITEM_TYPE_ENUM, item.i64("Type").unwrap_or(0));
        let id = item.str("Id").unwrap_or("").to_string();
        let count = item.i64("Count").unwrap_or(0);
        if id.is_empty() || count <= 0 {
            continue;
        }
        out.push(RewardBundle {
            id,
            count,
            item_type,
        });
    }
    out
}

/// 只读任务定义（不含 Rewards，用于批量扫描）。
fn meta_of(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    match pkg.record(MISSION_TABLE, "Missions", mission_id) {
        Some(rec) => Some(meta_from_record(pkg, mission_id, &rec, None)),
        None => act3d0_daily::mission(mission_id),
    }
}

fn meta_from_record(
    pkg: &Package,
    mission_id: &str,
    rec: &Record<'_>,
    bucket: Option<&str>,
) -> MissionDef {
    MissionDef {
        id: mission_id.to_string(),
        ty: bucket
            .map(str::to_string)
            .unwrap_or_else(|| enum_name(pkg, MISSION_TYPE_ENUM, rec.i64("Type").unwrap_or(0))),
        template: rec.str("Template").unwrap_or("").to_string(),
        template_type: rec.str("TemplateType").unwrap_or("").to_string(),
        param: str_list(rec, "Param"),
        pre_mission_ids: str_list(rec, "PreMissionIds"),
        unlock_condition: rec.str("UnlockCondition").unwrap_or("").to_string(),
        unlock_param: str_list(rec, "UnlockParam"),
        mission_group: rec.str("MissionGroup").unwrap_or("").to_string(),
        periodical_point: rec.i64("PeriodicalPoint").unwrap_or(0),
        have_sub_mission_to_unlock: rec.bool("HaveSubMissionToUnlock").unwrap_or(false),
        count_end_ts: rec.i64("CountEndTs").unwrap_or(-1),
        rewards: Vec::new(),
    }
}

/// 读任务定义（含奖励）。
pub fn load_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let Some(rec) = pkg.record(MISSION_TABLE, "Missions", mission_id) else {
        return act3d0_daily::mission(mission_id);
    };
    let mut meta = meta_from_record(pkg, mission_id, &rec, None);
    meta.rewards = rewards_of(pkg, &rec);
    Some(meta)
}

/// 读任务组定义。
pub fn load_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let Some(rec) = pkg.record(MISSION_TABLE, "MissionGroups", group_id) else {
        return act3d0_daily::group(group_id);
    };
    Some(GroupDef {
        ty: enum_name(pkg, MISSION_TYPE_ENUM, rec.i64("Type").unwrap_or(0)),
        pre_mission_group: rec.str("PreMissionGroup").unwrap_or("").to_string(),
        mission_ids: str_list(&rec, "MissionIds"),
        rewards: rewards_of(pkg, &rec),
        start_ts: rec.i64("StartTs").unwrap_or(-1),
        end_ts: rec.i64("EndTs").unwrap_or(-1),
    })
}

/// 读周期奖励定义（先查 DAILY 表，再查 WEEKLY 表）。
pub fn load_period_reward(pkg: &Package, reward_id: &str) -> Option<PeriodRewardDef> {
    if let Some(rec) = pkg.record(MISSION_TABLE, "PeriodicalRewards", reward_id) {
        return Some(PeriodRewardDef {
            is_weekly: false,
            id: reward_id.to_string(),
            cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
            group_id: rec.str("GroupId").unwrap_or("").to_string(),
            begin: 0,
            end: 0,
            rewards: rewards_of(pkg, &rec),
        });
    }
    if let Some((_, def)) = act3d0_daily::rewards().find(|(_, def)| def.id == reward_id) {
        return Some(def);
    }
    let rec = pkg.record(MISSION_TABLE, "WeeklyRewards", reward_id)?;
    Some(PeriodRewardDef {
        is_weekly: true,
        id: reward_id.to_string(),
        cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
        group_id: rec.str("GroupId").unwrap_or("").to_string(),
        begin: rec.i64("BeginTime").unwrap_or(0),
        end: rec.i64("EndTime").unwrap_or(0),
        rewards: rewards_of(pkg, &rec),
    })
}

/// 每日任务周期（时间窗 + 星期几）当前生效的 (任务组 id, 奖励组 id)。
///
/// 数据：`DailyMissionPeriodInfo[]`，每项 `{StartTime, EndTime, PeriodList[{Period[], MissionGroupId, RewardGroupId}]}`；
/// `Period` 是星期列表（1=周一 .. 7=周日）。同一天既有任务组也有奖励组（两者 id 不同）。
fn daily_period_groups(pkg: &Package, now: i64) -> (String, String) {
    if act3d0_daily::in_period(now) {
        return (act3d0_daily::GROUP.to_owned(), act3d0_daily::REWARD_GROUP.to_owned());
    }
    let Some(root) = pkg.root_record(MISSION_TABLE, "clz_Torappu_MissionTable") else {
        return (String::new(), String::new());
    };
    let Some(list) = root.list("DailyMissionPeriodInfo") else {
        return (String::new(), String::new());
    };
    // 星期与任务重置共用 04:00 游戏日；午夜到 04:00 仍属于前一日，不能提前切周末组。
    let weekday = (day_index(now) + 3).rem_euclid(7) + 1;
    let mut next_period = None;
    for i in 0..list.len() {
        let Some(period) = list.table(i) else {
            continue;
        };
        let start = period.i64("StartTime").unwrap_or(0);
        let end = period.i64("EndTime").unwrap_or(0);
        if (start..=end).contains(&now) {
            if let Some(groups) = daily_groups_for_weekday(&period, weekday) {
                return groups;
            }
        } else if now < start && next_period.as_ref().is_none_or(|(next, _)| start < *next) {
            next_period = Some((start, period));
        }
    }
    if let Some((_, period)) = next_period {
        if collection::historical_daily_point(pkg, now).is_some() {
            return daily_groups_for_weekday(&period, weekday).unwrap_or_default();
        }
    }
    (String::new(), String::new())
}

fn daily_groups_for_weekday(period: &Record<'_>, weekday: i64) -> Option<(String, String)> {
    let entries = period.list("PeriodList")?;
    for j in 0..entries.len() {
        let Some(entry) = entries.table(j) else { continue };
        let Some(days) = entry.list("Period") else { continue };
        if (0..days.len()).any(|k| days.i64(k) == Some(weekday)) {
            return Some((
                entry.str("MissionGroupId").unwrap_or("").to_string(),
                entry.str("RewardGroupId").unwrap_or("").to_string(),
            ));
        }
    }
    None
}

/// 当前生效的每日任务组 id（`MissionGroups` 的键；查不到返回空串）。
pub fn daily_mission_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).0
}

/// 当前生效的每日奖励组 id（按时间窗 + 星期几；查不到返回空串）。
pub fn daily_reward_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).1
}
/// 当前生效的每周奖励组 id：在时间窗覆盖 now 的配置里取 BeginTime 最大的一组
///（同一组的多档配置共享同一窗口；历史窗口可能重叠，不能按字典序取）。
pub fn weekly_reward_group(pkg: &Package, now: i64) -> String {
    let Some(keys) = pkg.keys(MISSION_TABLE, "WeeklyRewards") else {
        return String::new();
    };
    let mut best: Option<(i64, String)> = None;
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, "WeeklyRewards", &key) else {
            continue;
        };
        let begin = rec.i64("BeginTime").unwrap_or(0);
        let end = rec.i64("EndTime").unwrap_or(0);
        if now < begin || now > end {
            continue;
        }
        let Some(group) = rec.str("GroupId") else {
            continue;
        };
        if best.as_ref().map(|(b, _)| begin > *b).unwrap_or(true) {
            best = Some((begin, group.to_string()));
        }
    }
    best.map(|(_, group)| group).unwrap_or_default()
}

/// 当前奖励组的全部档位（按 SortIndex 升序）。自动兑换必须按表里的档位走，
/// 不能只遍历存档里已有的键：新周期首次领取时存档还没有当前组的键。
fn period_rewards_for_group(
    pkg: &Package,
    is_weekly: bool,
    group: &str,
    now: i64,
) -> Vec<(i64, PeriodRewardDef)> {
    let container = if is_weekly {
        "WeeklyRewards"
    } else {
        "PeriodicalRewards"
    };
    let mut out = Vec::new();
    for key in pkg.keys(MISSION_TABLE, container).unwrap_or_default() {
        let Some(rec) = pkg.record(MISSION_TABLE, container, &key) else {
            continue;
        };
        let def = PeriodRewardDef {
            is_weekly,
            id: key.clone(),
            cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
            group_id: rec.str("GroupId").unwrap_or("").to_string(),
            begin: rec.i64("BeginTime").unwrap_or(0),
            end: rec.i64("EndTime").unwrap_or(0),
            rewards: rewards_of(pkg, &rec),
        };
        if !group.is_empty() && def.group_id != group {
            continue;
        }
        if group.is_empty() && is_weekly && (now < def.begin || now > def.end) {
            continue;
        }
        let sort = rec.i64("SortIndex").unwrap_or(0);
        out.push((sort, def));
    }
    if !is_weekly && group == act3d0_daily::REWARD_GROUP {
        out.extend(act3d0_daily::rewards().filter(|(_, def)| {
            pkg.record(MISSION_TABLE, container, &def.id).is_none()
        }));
    }
    out.sort_by_key(|(sort, _)| *sort);
    if !is_weekly {
        if let Some(point_id) = collection::historical_daily_point(pkg, now) {
            collection::add_historical_daily_points(&point_id, &mut out);
        }
    }
    out
}

// —— 状态路径与读写 ——

fn state_path<'a>(bucket: &'a str, mission_id: &'a str) -> [&'a str; 4] {
    ["mission", "missions", bucket, mission_id]
}

fn state_of(state: &mut PlayerState, bucket: &str, mission_id: &str) -> i64 {
    let path = state_path(bucket, mission_id);
    state
        .get_i64(&[path[0], path[1], path[2], path[3], "state"])
        .unwrap_or(0)
}

fn stage_state(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn stage_complete_times(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0)
}

fn int_or(text: &str, default: i64) -> i64 {
    text.parse::<i64>().unwrap_or(default)
}

/// 前置任务 + 关卡解锁条件判定。
pub fn is_unlocked(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> bool {
    let Some(meta) = meta_of(pkg, mission_id) else {
        return false;
    };
    conditions_met(state, pkg, &meta)
}

fn conditions_met(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    // MAIN 的顺序、SUB 的出现与 GUIDE 的阶段都在组级前置中，不能只检查任务级前置。
    // ACTIVITY / SPECIAL_OPERATOR 使用各自内容表，不借用 MissionTable 的组命名空间。
    if !matches!(
        meta.ty.as_str(),
        ACTIVITY_MISSION_TYPE | SPECIAL_OPERATOR_MISSION_TYPE
    ) && !meta.mission_group.is_empty()
        && load_group(pkg, &meta.mission_group).is_some_and(|group| !group_unlocked(state, &group))
    {
        return false;
    }
    for pre in &meta.pre_mission_ids {
        let pre_bucket = if matches!(
            meta.ty.as_str(),
            ACTIVITY_MISSION_TYPE | SPECIAL_OPERATOR_MISSION_TYPE
        ) {
            // 这两张数据表不在 MissionTable 的类型枚举中；前置留在各自的存档桶。
            meta.ty.clone()
        } else {
            let Some(pre_meta) = meta_of(pkg, pre) else {
                return false;
            };
            pre_meta.ty
        };
        if state_of(state, &pre_bucket, pre) != MISSION_STATE_CLAIMED {
            return false;
        }
    }
    if !meta.unlock_condition.is_empty() && meta.unlock_condition != "StageCondition" {
        return false;
    }
    if meta.unlock_condition == "StageCondition" {
        if meta.unlock_param.len() < 2 {
            return false;
        }
        let min_state = int_or(&meta.unlock_param[0], 1);
        let stage_id = &meta.unlock_param[1];
        if stage_state(state, stage_id) < min_state {
            return false;
        }
    }
    true
}

fn group_unlocked(state: &mut PlayerState, group: &GroupDef) -> bool {
    group.pre_mission_group.is_empty()
        || state.get_i64(&["mission", "missionGroups", &group.pre_mission_group]) == Some(1)
}

fn group_tasks_claimed(state: &mut PlayerState, pkg: &Package, group: &GroupDef) -> bool {
    !group.mission_ids.is_empty()
        && group.mission_ids.iter().all(|id| {
            meta_of(pkg, id)
                .is_some_and(|meta| state_of(state, &meta.ty, id) == MISSION_STATE_CLAIMED)
        })
}

/// 没有独立组奖励的组，在组内所有任务领取后自动完成；有奖励的 GUIDE 组仍须显式领奖。
fn complete_rewardless_group(
    state: &mut PlayerState,
    pkg: &Package,
    group_id: &str,
) -> Result<bool, RuleError> {
    let Some(group) = load_group(pkg, group_id) else {
        return Ok(false);
    };
    if !group.rewards.is_empty() || !group_tasks_claimed(state, pkg, &group) {
        return Ok(false);
    }
    Ok(state.set_i64(&["mission", "missionGroups", group_id], 1)?)
}

/// 导入旧档可能已有全部领取状态，却缺少无奖励组完成标记。只补标记，不补发奖励。
fn repair_completed_groups(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
        if state.get_i64(&["mission", "missionGroups", &id]) != Some(1)
            && complete_rewardless_group(state, pkg, &id)?
        {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 组奖励领取标记的键：`missionGroup` 缺省时退化为任务 id（与官方 `missionGroups` 一致）。
fn group_key_of(meta: &MissionDef) -> &str {
    if meta.mission_group.is_empty() {
        meta.id.as_str()
    } else {
        meta.mission_group.as_str()
    }
}

fn progress_of(state: &mut PlayerState, meta: &MissionDef) -> Vec<(i64, i64)> {
    let path = state_path(&meta.ty, &meta.id);
    let Some(value) = state.get(&[path[0], path[1], path[2], path[3], "progress"]) else {
        return Vec::new();
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array
        .iter()
        .map(|entry| {
            (
                entry.get("target").and_then(|v| v.as_i64()).unwrap_or(0),
                entry.get("value").and_then(|v| v.as_i64()).unwrap_or(0),
            )
        })
        .collect()
}

fn progress_full(state: &mut PlayerState, meta: &MissionDef) -> bool {
    let progress = progress_of(state, meta);
    !progress.is_empty()
        && progress
            .iter()
            .all(|(target, value)| *target > 0 && value >= target)
}

/// 写任务节点：state + 单条 progress（官方结构；历史存档里被复制成 29 条的脏数据也归一）。
fn set_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let target = target.max(1);
    let value = value.max(0).min(target);
    write_node(state, meta, node_state, target, value)
}

/// 写入任务节点（不做 value 夹取，调用方负责口径）。
fn write_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    write_mission_node(state, &meta.ty, &meta.id, node_state, target, value)
}

pub(crate) fn write_mission_node(
    state: &mut PlayerState,
    bucket: &str,
    mission_id: &str,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let node = json!({
        "state": node_state,
        "progress": [{ "target": target, "value": value }],
    });
    let path = state_path(bucket, mission_id);
    let current = state.get(&path);
    if current.as_ref() == Some(&node) {
        return Ok(false);
    }
    state.set_value(&path, node)?;
    Ok(true)
}

pub(crate) fn act13side_mission_progress(state: &mut PlayerState, id: &str) -> (i64, i64) {
    let node = state.get(&state_path(ACTIVITY_MISSION_TYPE, id));
    let status = node.as_ref().and_then(|node| node["state"].as_i64()).unwrap_or(0);
    let value = node.as_ref().and_then(|node| node["progress"][0]["value"].as_i64()).unwrap_or(0);
    (status, value)
}

pub(crate) fn write_act13side_mission(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    write_mission_node(state, ACTIVITY_MISSION_TYPE, id, status, target, value.clamp(0, target))
}

/// 写入「目标值与真实门槛分离」的任务节点（模板 GainTeamChar）。
///
/// 官方存档里该模板的 `progress.target` 恒为 1，而 `value` 会累计到 Param[1]
/// （guide_43=1、guide_48=3，真实存档 guide_48 就是 `value:3/target:1`），
/// 所以不能复用 [`set_node`]（它把 value 夹到 target，永远最多到 1）。
fn set_team_char_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    target: i64,
    value: i64,
    cap: i64,
) -> Result<bool, RuleError> {
    let target = target.max(1);
    let value = value.max(0).min(cap.max(1));
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

// —— 模板回算 ——

fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
    let Some(rec) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id) else {
        return 0;
    };
    // 内容包的 Rarity 是整数枚举（TIER_1=0 … TIER_6=5），任务参数用 1 基星级（4/5/6）。
    if let Some(rarity) = rec.i64("Rarity") {
        return rarity + 1;
    }
    let Some(rarity) = rec.str("Rarity") else {
        return 0;
    };
    match rarity.rsplit_once('_') {
        Some((_, digits)) => digits.parse::<i64>().unwrap_or(0),
        None => 0,
    }
}

fn char_profession(pkg: &Package, char_id: &str) -> String {
    let Some(rec) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id) else {
        return String::new();
    };
    // 内容包里 Profession 是 int 枚举（enum__Torappu_ProfessionCategory，如 CASTER/PIONEER），
    // 旧实现按字符串读 → 恒空 → 带职业筛选的 HasChar 任务永远判不中。
    if let Some(value) = rec.i64("Profession") {
        return pkg
            .enum_name(PROFESSION_ENUM, value)
            .unwrap_or("")
            .to_string();
    }
    rec.str("Profession").unwrap_or("").to_string()
}

/// HasChar：Param = [分支, 需要数量, 精英阶段(evolvePhase), 需要等级, 需要星级(-1/0=不限), 职业(ALL=不限)]。
///
/// 返回「满足条件的干员数」。官方事件按干员逐个 +1（进度可超过目标位，真实档
/// `sub_15` = 3/1、`sub_11` = 2/1），因此这里返回真实计数、交给调用方按 target_of 判定；
/// Param[2] 是精英阶段门槛（真实档 `sub_10025` = `1,1,1,10,-1,PIONEER` 要求精一），
/// 旧实现漏判该位会把精零干员算进「精一 10 级」任务。
fn has_char_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    // Param = [变体, 需要数量, 精英阶段, 需要等级, 需要星级, 职业]
    if meta.param.len() < 5 {
        return -1;
    }
    let need_phase = int_or(&meta.param[2], 0);
    let need_level = int_or(&meta.param[3], 1);
    let need_rarity = int_or(&meta.param[4], -1);
    let profession = meta
        .param
        .get(5)
        .cloned()
        .unwrap_or_else(|| "ALL".to_string());
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let level = state
            .get_i64(&["troop", "chars", inst.as_str(), "level"])
            .unwrap_or(0);
        let phase = state
            .get_i64(&["troop", "chars", inst.as_str(), "evolvePhase"])
            .unwrap_or(0);
        // 精英化后等级归 1；更高阶段已跨过低阶段的等级门槛。
        if phase < need_phase || (phase == need_phase && level < need_level) {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        // 三星养成返还指定的是三星干员，四/五星不能代替。
        if need_rarity > 0 && char_rarity(pkg, &char_id) != need_rarity {
            continue;
        }
        if profession != "ALL" && char_profession(pkg, &char_id) != profession {
            continue;
        }
        matched += 1;
    }
    matched
}

/// HasEquipment：Param = [变体, 稀有度(^), 装备等级(^), 目标数量]。
///
/// 精二干员（evolvePhase >= 2）身上每个「已解锁 ADVANCED、稀有度命中且等级命中」的模组各计 1；
/// 返回真实命中数（目标位是 Param[3]，官方进度可超额）。
fn has_equipment_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let rarities: Vec<i64> = meta.param[1]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let levels: Vec<i64> = meta.param[2]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let phase = state
            .get_i64(&["troop", "chars", inst.as_str(), "evolvePhase"])
            .unwrap_or(0);
        if phase < 2 {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let rarity = char_rarity(pkg, &char_id);
        if !rarities.is_empty() && !rarities.contains(&rarity) {
            continue;
        }
        let Some(equip) = state.get(&["troop", "chars", inst.as_str(), "equip"]) else {
            continue;
        };
        let Some(map) = equip.as_object() else {
            continue;
        };
        for (equip_id, entry) in map {
            if entry.get("locked").and_then(Value::as_i64) != Some(0) {
                continue;
            }
            let Some(def) = pkg.record("uniequip_table", "EquipDict", equip_id) else {
                continue;
            };
            // INITIAL 是精二默认的干员证章；只有真正解锁的 ADVANCED 模组才计数。
            if def.i64("Type") != Some(1) || def.str("CharId") != Some(char_id.as_str()) {
                continue;
            }
            let level = entry
                .get("level")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if levels.is_empty() || levels.contains(&level) {
                matched += 1;
            }
        }
    }
    matched
}

/// HasRoom：Param = [变体, 目标房间数, 需要等级, 房间类型]。
///
/// 返回「等级达标且已建成的该类型房间数」（目标位 Param[1]，真实档 `guide_54` = 2 间
/// 2 级发电站 target=2，旧实现恒定返回 1 会把 target 写成 1、提前判定完成）。
fn has_room_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let need_level = int_or(&meta.param[2], 1);
    let room_type = &meta.param[3];
    let Some(slots) = state.object_keys(&["building", "roomSlots"]) else {
        return 0;
    };
    let mut matched = 0;
    for slot in slots {
        let room_id = state
            .get_str(&["building", "roomSlots", slot.as_str(), "roomId"])
            .unwrap_or_default();
        if room_id != *room_type {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "level"])
            .unwrap_or(0);
        let slot_state = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "state"])
            .unwrap_or(0);
        if level >= need_level && slot_state == 2 {
            matched += 1;
        }
    }
    matched
}

/// DiyComfort：分支 0 统计达标宿舍数，分支 1 统计全部已建成宿舍的总氛围值。
fn diy_comfort_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let branch = param_at(meta, 0);
    if !matches!(branch, "0" | "1") || meta.param.len() < 2 {
        return -1;
    }
    let need = int_or(param_at(meta, 2), 0);
    if branch == "0" && need <= 0 {
        return -1;
    }
    let mut value: i64 = 0;
    for slot in state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
    {
        if state
            .get_str(&["building", "roomSlots", &slot, "roomId"])
            .as_deref()
            != Some("DORMITORY")
            || state.get_i64(&["building", "roomSlots", &slot, "state"]) != Some(2)
            || state
                .get_i64(&["building", "roomSlots", &slot, "level"])
                .unwrap_or(0)
                < 1
        {
            continue;
        }
        let Some(comfort) = state.get_i64(&["building", "rooms", "DORMITORY", &slot, "comfort"])
        else {
            continue;
        };
        let comfort = comfort.max(0);
        value = value.saturating_add(if branch == "0" {
            i64::from(comfort >= need)
        } else {
            comfort
        });
    }
    value
}

/// 从存档回算模板进度；返回 -1 表示该模板无法状态回算（保持原值）。
fn evaluate_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if let Some(value) = act3d0_daily::cumulative(state, meta) {
        return value;
    }
    match meta.template.as_str() {
        "CompleteMainStage" if meta.param.len() >= 3 => {
            let stage_id = &meta.param[1];
            let target = int_or(&meta.param[2], 1).max(1);
            stage_complete_times(state, stage_id).min(target)
        }
        "CompleteStage" if meta.param.len() >= 2 => {
            let branch = param_at(meta, 0);
            let joined = param_at(meta, 1);
            match branch {
                // 分支 0：指定关卡（^ 分隔）三星通关各计 1 —— 用存档 completeTimes 回算。
                "0" => {
                    let target = int_or(param_at(meta, 2), 1).max(1);
                    let mut times = 0;
                    for one in joined.split('^') {
                        if stage_state(state, one) >= 2 {
                            times += stage_complete_times(state, one);
                        }
                    }
                    times.min(target)
                }
                // 分支 2：任意关卡通关状态达到 param[1] 的次数（存档无法区分离散场次，保持原值）。
                // 分支 3/4：演习 / 突袭关节，无法从存档回算。
                _ => -1,
            }
        }
        "CompleteAnyStage" if meta.param.len() >= 3 => {
            let joined = &meta.param[1];
            let mut need_state = int_or(&meta.param[2], 2);
            if need_state > 3 {
                need_state = 3;
            }
            for stage_id in joined.split('^') {
                if stage_state(state, stage_id) >= need_state {
                    return 1;
                }
            }
            0
        }
        "HasChar" => has_char_value(state, pkg, meta),
        "HasRoom" => has_room_value(state, meta),
        "DiyComfort" => diy_comfort_value(state, meta),
        "CharIntimacy" => char_intimacy_value(state, pkg, meta),
        "HasEquipment" => has_equipment_value(state, pkg, meta),
        // 玩家等级（Param[1] 目标等级）：直接读存档等级回算。
        "UpgradePlayer" if meta.param.len() >= 2 => state
            .get_i64(&["status", "level"])
            .unwrap_or(0)
            .max(0)
            .min(int_or(&meta.param[1], 1).max(1)),
        // 势力全员收集：按当前存档已全员收集的势力数回算（真实门槛在 Param[1]）。
        "GainTeamChar" => {
            let cap = int_or(param_at(meta, 1), 1).max(1);
            completed_power_count(state, pkg).min(cap)
        }
        _ => -1,
    }
}

/// 回算单个任务（仅 state=2），返回是否已达成。
///
/// 口径（真实档对拍）：目标位用 [`target_of`]；进度只增不减——官方存档存在 value>target
/// 的超额样本，回算不得把已存档的大值写小；达成后仍留 state=2（客户端显示可领取），
/// 由 confirm 置 3 并发奖。
fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE {
        return Ok(false);
    }
    let value = evaluate_value(state, pkg, meta);
    if value < 0 {
        return Ok(false);
    }
    let progress = progress_of(state, meta);
    if progress.is_empty() {
        return Ok(false);
    }
    let stored_value = progress[0].1;
    // 官方进度只增不减：真实档存在 value > target 的超额样本（guide_34 = 12/1、
    // guide_66 = 22795/500、sub_15 = 3/1），回算不得把已存档的大值写小。
    let value = value.max(stored_value).max(0);
    // GainTeamChar：官方存档 target 恒为 1，真实门槛在 Param[1]（guide_43=1、guide_48=3），
    // 因此数值按 Param[1] 封顶、写回仍保留官方 target=1 的形状。
    if meta.template == "GainTeamChar" {
        let cap = int_or(param_at(meta, 1), 1).max(1);
        let capped = value.min(cap);
        set_team_char_node(state, meta, 1, capped, cap)?;
        return Ok(capped >= cap);
    }
    // 目标位统一取数据表口径（真实档 477 条节点逐条对拍一致）。
    let target = target_of(meta);
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
    Ok(value >= target)
}

// —— 公开的进度推进入口 ——

/// 关卡通关：推进 CompleteMainStage / CompleteAnyStage 模板的任务。
pub fn on_stage_cleared(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    _complete_times: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if mainss::permanent_activity(pkg, &meta).is_some() {
            continue;
        }
        let hit = match meta.template.as_str() {
            "CompleteMainStage" => meta.param.get(1).map(String::as_str) == Some(stage_id),
            // 只有分支 0（指定关卡列表）是「命中该关」语义；分支 2/3/4 由战斗事件处理。
            "CompleteStage" => {
                meta.param.first().map(String::as_str) == Some("0")
                    && meta
                        .param
                        .get(1)
                        .map(|joined| joined.split('^').any(|one| one == stage_id))
                        .unwrap_or(false)
            }
            "CompleteAnyStage" => meta
                .param
                .get(1)
                .map(|joined| joined.split('^').any(|one| one == stage_id))
                .unwrap_or(false),
            _ => false,
        };
        if !hit {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        // 从已落库的关卡状态回算，保留星级门槛、多关卡之和与进度单调性。
        // 不能把某一关 completeTimes 无条件当作 CompleteAnyStage 的完成值。
        let before = state.version();
        refresh_mission(state, pkg, &meta)?;
        if state.version() != before {
            touched += 1;
        }
    }
    touched += unlock_ready_missions(state, pkg)?;
    touched += sync_sub_missions(state, pkg)?;
    Ok(touched)
}

/// 事件推进：把同模板的所有进行中任务 +delta（参考实现 addProgress）。
pub fn add_progress(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != template {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((target, value)) = progress.first().copied() else {
            continue;
        };
        if target <= 0 || value >= target {
            continue;
        }
        // 官方事件累加不夹到 target：真实档在 value > target 的样本（guide_66 = 22795/500），
        // 一次事件可能带来超过目标的增量（逐干员/整批结算），夹取会导致存档形状与官服不一致。
        let next = value.saturating_add(delta);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 通用推进：按模板过滤，其它条件与 `add_progress` 一致（只推进进行中、已解锁、未满的任务）。
fn add_progress_where(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    delta: i64,
    accept: &dyn Fn(&MissionDef) -> bool,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    let mut touched = 0;
    if template != "NormalGacha" {
        let now = last_refresh_ts(state);
        touched += act3d0_daily::advance(state, pkg, now, template, delta, accept)?;
    }
    for mission_id in pkg.keys(MISSION_TABLE, "Missions").unwrap_or_default() {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != template || meta.mission_group == act3d0_daily::GROUP {
            continue;
        }
        if !accept(&meta) {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((target, value)) = progress.first().copied() else {
            continue;
        };
        if target <= 0 || value >= target {
            continue;
        }
        // 同 add_progress：官方事件累加不夹到 target（真实档存在超额样本）。
        let next = value.saturating_add(delta);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 信赖点 → 显示百分比（favor_table.FavorFrames；到 MaxFavor 为 200）。
///
/// 与勋章引擎同口径：最大值为 200%，帧表向下取最近一档。
fn favor_percent_of(pkg: &Package, favor_point: i64) -> i64 {
    let Some(root) = pkg.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    let max_favor = root.i64("MaxFavor").unwrap_or(DEFAULT_MAX_FAVOR);
    if favor_point >= max_favor {
        return 200;
    }
    let Some(frames) = root.list("FavorFrames") else {
        return 0;
    };
    let mut percent = 0;
    for index in 0..frames.len() {
        let Some(frame) = frames.table(index) else {
            continue;
        };
        let Some(data) = frame.table("Data") else {
            continue;
        };
        let need = data.i64("FavorPoint").unwrap_or(i64::MAX);
        if favor_point >= need {
            percent = data.i64("Percent").unwrap_or(percent);
        }
    }
    percent
}

/// 状态回算：信赖达到 Param[2]% 的干员数（`CharIntimacy`）。
fn char_intimacy_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    // Param = [占位, 目标干员数, 信赖百分比阈值]
    if meta.param.len() < 3 {
        return -1;
    }
    let need = int_or(&meta.param[2], 0);
    if need <= 0 {
        return -1;
    }
    let Some(chars) = state.get(&["troop", "chars"]) else {
        return 0;
    };
    let Some(map) = chars.as_object() else {
        return 0;
    };
    let mut matched = 0;
    for char in map.values() {
        let point = char
            .get("favorPoint")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        if favor_percent_of(pkg, point) >= need {
            matched += 1;
        }
    }
    matched
}

/// 事件：提升干员潜能（`BoostPotential` 分支 1，按提升后的潜能等级判定）。
pub fn on_boost_potential(
    state: &mut PlayerState,
    pkg: &Package,
    target_rank: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, "BoostPotential", 1, &|meta| {
        param_at(meta, 0) == "1" && target_rank >= int_or(param_at(meta, 2), 1)
    })
}

/// 事件：保存编队（`SquadFormation` 分支 0，每次 +1）。
pub fn on_squad_formation(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SquadFormation", "0", 1)
}

/// 事件：编队改名（`ChangeSquadName` 分支 0，每次 +1）。
pub fn on_change_squad_name(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "ChangeSquadName", "0", 1)
}

/// 事件：编辑名片（`EditBusinessCard` 分支 0，每次 +1）。
pub fn on_edit_business_card(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "EditBusinessCard", "0", 1)
}

/// 事件：设置助战干员列表（`SetAssistCharList` 分支 1，每次 +1）。
pub fn on_set_assist_char_list(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SetAssistCharList", "1", 1)
}

/// 事件：设置基建助战位（`SetBuildingAssist` 分支 0，每次 +1）。
pub fn on_set_building_assist(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SetBuildingAssist", "0", 1)
}

/// 事件：发送线索（`SendClue` 分支 0，每次 +1）。
pub fn on_send_clue(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress_branch(state, pkg, "SendClue", "0", 1)?
        + advance_collection_branch(state, pkg, now, "SendClue", "0", 1)?)
}

/// 事件：访问好友基建（`VisitBuilding` 分支 0，每次 +1）。
pub fn on_visit_building(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "VisitBuilding", "0", 1)
}

/// 事件：干员心情（基建 ap）恢复（`RecoverCharBaseAp` 分支 0，按恢复人数累加）。
pub fn on_recover_char_base_ap(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_branch(state, pkg, "RecoverCharBaseAp", "0", count)
}

/// 模板参数取值（越界返回空串）。
fn param_at(meta: &MissionDef, index: usize) -> &str {
    meta.param.get(index).map(String::as_str).unwrap_or("")
}

/// 按模板参数分支（`Param[0]`）推进进度：事件驱动型模板用。
pub fn add_progress_branch(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, template, delta, &|meta| {
        param_at(meta, 0) == branch
    })
}

fn advance_collection_branch(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    collection::advance(state, pkg, now, template, delta, |params| {
        params.first().is_some_and(|param| param == branch)
    })
}

/// 事件：开始一次公开招募（`NormalGacha` / `BoostNormalGacha` 各 +1）。
pub fn on_recruit_start(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "NormalGacha", "0", 1)?;
    touched += add_progress_branch(state, pkg, "BoostNormalGacha", "0", 1)?;
    Ok(touched)
}

/// 事件：商店购买成功。
///
/// 参考实现 `BuyShopItem` 分支语义：0 = LS/HS/ES 各计 1；1 = 信用商店（SOCIAL）计 1；
/// 3 = 信用商店按花费的社交点累计。
pub fn on_shop_purchase(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    shop_type: &str,
    social_point: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    match shop_type {
        "LS" | "HS" | "ES" => {
            touched += add_progress_branch(state, pkg, "BuyShopItem", "0", 1)?;
        }
        "SOCIAL" => {
            touched += add_progress_branch(state, pkg, "BuyShopItem", "1", 1)?;
            if social_point > 0 {
                touched += add_progress_branch(state, pkg, "BuyShopItem", "3", social_point)?;
                touched += advance_collection_branch(state, pkg, now, "BuyShopItem", "3", social_point)?;
            }
        }
        _ => {}
    }
    Ok(touched)
}

/// 事件：制造站结算收集产物。
///
/// `ManufactureItem` 分支：1 = 任意产出按数量累加；0 = 指定物品（Param[2]）累加数量；
/// 2 = 物品集合（Param[2] 以 `#` 分隔）命中任意一个计 1（此处按产出数量累加，与分支 0 同口径）。
pub fn on_manufacture_settle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gained: &[(String, i64)],
    total: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if total > 0 {
        touched += add_progress_branch(state, pkg, "ManufactureItem", "1", total)?;
    }
    for (item_id, count) in gained {
        if *count <= 0 {
            continue;
        }
        let wanted = item_id.as_str();
        touched += add_progress_where(
            state,
            pkg,
            "ManufactureItem",
            *count,
            &|meta| match param_at(meta, 0) {
                "0" => param_at(meta, 2) == wanted,
                "2" => param_at(meta, 2).split('#').any(|value| value == wanted),
                _ => false,
            },
        )?;
        touched += collection::advance(state, pkg, now, "ManufactureItem", *count, |params| {
            params.first().is_some_and(|branch| branch == "0")
                && params.get(2).is_some_and(|item| item == wanted)
        })?;
    }
    Ok(touched)
}

/// 事件：贸易站成功交付订单；分支 0 只认指定货物，分支 1 认任意货物。
pub fn on_delivery_order(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    delivery_item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_where(state, pkg, "DeliveryOrder", count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == delivery_item_id
    })?;
    touched += add_progress_branch(state, pkg, "DeliveryOrder", "1", count)?;
    touched += advance_collection_branch(state, pkg, now, "DeliveryOrder", "1", count)?;
    Ok(touched)
}

/// 事件：加工站合成（`WorkshopSynthesis` 分支 0，按产物 id 与数量累加）。
pub fn on_workshop_synthesis(
    state: &mut PlayerState,
    pkg: &Package,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_where(state, pkg, "WorkshopSynthesis", count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == item_id
    })
}

/// 事件：干员升级（`UpgradeChar` 分支 0 计次；分支 1 按升级后的精英阶段与等级判定）。
pub fn on_char_upgrade(
    state: &mut PlayerState,
    pkg: &Package,
    char_inst_id: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeChar", "0", 1)?;
    if char_inst_id > 0 {
        let key = char_inst_id.to_string();
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(0);
        touched += add_progress_where(state, pkg, "UpgradeChar", 1, &|meta| {
            param_at(meta, 0) == "1"
                && phase >= int_or(param_at(meta, 2), 0)
                && level >= int_or(param_at(meta, 3), 0)
        })?;
    }
    Ok(touched)
}

/// 事件：干员精英化（`EvolveChar` 分支 1，按目标精英阶段判定）。
pub fn on_evolve_char(
    state: &mut PlayerState,
    pkg: &Package,
    new_phase: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, "EvolveChar", 1, &|meta| {
        param_at(meta, 0) == "1" && new_phase >= int_or(param_at(meta, 2), 1)
    })
}

/// 事件：技能升级（`UpgradeSkill` 分支 0 计次；分支 1 记录达到的最高等级）。
pub fn on_upgrade_skill(
    state: &mut PlayerState,
    pkg: &Package,
    target_level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSkill", "0", 1)?;
    if target_level <= 0 {
        return Ok(touched);
    }
    for id in pkg.keys(MISSION_TABLE, "Missions").unwrap_or_default() {
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        if meta.template != "UpgradeSkill"
            || param_at(&meta, 0) != "1"
            || state_of(state, &meta.ty, &id) != MISSION_STATE_ACTIVE
            || !is_unlocked(state, pkg, &id)
        {
            continue;
        }
        let Some((target, value)) = progress_of(state, &meta).first().copied() else {
            continue;
        };
        if value < target
            && target_level > value
            && write_node(state, &meta, MISSION_STATE_ACTIVE, target, target_level)?
        {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件：领取昨日社交点（`ReceiveSocialPoint` 分支 0 按点数累加、分支 1 每次领取计 1）。
pub fn on_receive_social_point(
    state: &mut PlayerState,
    pkg: &Package,
    points: i64,
) -> Result<usize, RuleError> {
    if points <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_branch(state, pkg, "ReceiveSocialPoint", "0", points)?;
    touched += add_progress_branch(state, pkg, "ReceiveSocialPoint", "1", 1)?;
    Ok(touched)
}

/// 事件：基建领取干员信赖（`GainIntimacy` 分支 0，按成功互动次数累加）。
pub fn on_gain_intimacy(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    Ok(add_progress_branch(state, pkg, "GainIntimacy", "0", count)?
        + advance_collection_branch(state, pkg, now, "GainIntimacy", "0", count)?)
}

// —— 任务组（SUB 新手任务链）——

fn suffix_of(mission_id: &str) -> i64 {
    mission_id
        .rsplit_once('_')
        .and_then(|(_, tail)| tail.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

fn group_mission_ids(pkg: &Package, group: &str) -> Vec<String> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Vec::new();
    };
    let mut ids: Vec<String> = Vec::new();
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.ty == "SUB" && meta.mission_group == group {
            ids.push(mission_id);
        }
    }
    ids.sort_by(|a, b| {
        let (na, nb) = (suffix_of(a), suffix_of(b));
        na.cmp(&nb).then_with(|| a.cmp(b))
    });
    ids
}

fn ensure_group(state: &mut PlayerState, pkg: &Package, group: &str) -> Result<usize, RuleError> {
    // 已完成组的任务可能已在历史清理/导入时移除；完成标记阻止重新生成可领奖节点。
    if state.get_i64(&["mission", "missionGroups", group]) == Some(1) {
        return Ok(0);
    }
    let Some(def) = load_group(pkg, group) else {
        return Ok(0);
    };
    if !group_unlocked(state, &def) {
        return Ok(0);
    }
    let ids = group_mission_ids(pkg, group);
    if ids.is_empty() {
        return Ok(0);
    }
    let mut created = 0;
    for mission_id in &ids {
        if state.contains(&["mission", "missions", "SUB", mission_id.as_str()]) {
            continue;
        }
        let Some(meta) = meta_of(pkg, mission_id) else {
            continue;
        };
        // 一组可以有多个并行链头/后继。可见性由表中的前置和关卡条件决定，
        // 不能把数字后缀顺序当作一条串行链（如 sub_7 与 sub_8 同时开放）。
        let node_state = if is_unlocked(state, pkg, mission_id) {
            MISSION_STATE_ACTIVE
        } else {
            MISSION_STATE_LOCKED
        };
        // 目标位按内容包口径（组内既有「满足即完成」也有「N 次/N 名」型任务，
        // 真实档 sub_13 target=2、sub_25 target=5、sub_163 target=2）。
        if set_node(state, &meta, node_state, target_of(&meta), 0)? {
            created += 1;
        }
        if node_state == MISSION_STATE_ACTIVE {
            refresh_mission(state, pkg, &meta)?;
        }
    }
    if let Some(head) = ids.first() {
        if let Some(meta) = meta_of(pkg, head) {
            // 组奖励领取标记：只在缺失时补 0；已有 1（已领过）不回退。
            let group_key = group_key_of(&meta);
            if state
                .get_i64(&["mission", "missionGroups", group_key])
                .is_none()
            {
                state.set_i64(&["mission", "missionGroups", group_key], 0)?;
            }
        }
    }
    Ok(created)
}

/// 已领取 GUIDE 组奖励后，下一组整组开放；缺失节点才播种，既有历史状态不重建。
fn seed_following_guide_groups(
    state: &mut PlayerState,
    pkg: &Package,
    completed_group: &str,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
        let Some(group) = load_group(pkg, &id) else {
            continue;
        };
        if group.ty != "GUIDE"
            || group.pre_mission_group != completed_group
            || !group_unlocked(state, &group)
            || state.get_i64(&["mission", "missionGroups", &id]) == Some(1)
        {
            continue;
        }
        for mission_id in &group.mission_ids {
            let Some(meta) = meta_of(pkg, mission_id) else {
                continue;
            };
            if state.contains(&state_path(&meta.ty, mission_id)) {
                continue;
            }
            let holding = if is_unlocked(state, pkg, mission_id) {
                MISSION_STATE_ACTIVE
            } else {
                MISSION_STATE_LOCKED
            };
            if set_node(state, &meta, holding, target_of(&meta), 0)? {
                touched += 1;
            }
            if holding == MISSION_STATE_ACTIVE {
                refresh_mission(state, pkg, &meta)?;
            }
        }
        if !state.contains(&["mission", "missionGroups", &id]) {
            state.set_i64(&["mission", "missionGroups", &id], 0)?;
        }
    }
    Ok(touched)
}

// —— 势力（mainPower）全员收集（模板 GainTeamChar）——
//
// 归属口径对齐参考实现（kernel/util/team-power.ts + character/team-power.ts）：
// 干员的 mainPower / subPower（NationId/GroupId/TeamId，另兼容直接字段）命中
// handbook_team_table 的 powerId 即视为该势力成员；一个干员可同时属于多个势力
// （国家 / 组织 / 小队）。某势力成员全部拥有 ⇒ 该势力「全员收集达成」。

struct PowerIndex {
    /// powerId → 成员干员 id 列表（只保留 handbook_team_table 里登记、且有成员的势力）。
    members: HashMap<String, Vec<String>>,
}

static POWER_INDEX: Mutex<Option<(usize, Arc<PowerIndex>)>> = Mutex::new(None);

/// 从一个记录里读势力归属（字段名兼容 PowerData 与 CharacterData 直接字段）。
fn power_ids_of(record: &Record<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for field in ["NationId", "GroupId", "TeamId", "PowerId"] {
        if let Some(value) = record.str(field).map(str::trim).filter(|v| !v.is_empty()) {
            out.push(value.to_string());
        }
    }
    out
}

/// 懒建势力成员表（按 package 指针缓存；内容包热更后进程重启即刷新）。
fn power_index(package: &Package) -> Arc<PowerIndex> {
    let key = package as *const Package as usize;
    if let Some((cached, index)) = POWER_INDEX.lock().unwrap().as_ref() {
        if *cached == key {
            return Arc::clone(index);
        }
    }
    let teams = package
        .keys(HANDBOOK_TEAM_TABLE, HANDBOOK_TEAMS_CONTAINER)
        .unwrap_or_default();
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for team in teams {
        members.insert(team, Vec::new());
    }
    if let Some(chars) = package.keys(CHARACTER_TABLE, CHARACTER_CONTAINER) {
        for char_id in chars {
            let Some(record) =
                package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id.as_str())
            else {
                continue;
            };
            let mut ids = power_ids_of(&record);
            if let Some(main) = record.table("MainPower") {
                ids.extend(power_ids_of(&main));
            }
            if let Some(subs) = record.list("SubPower") {
                for index in 0..subs.len() {
                    if let Some(sub) = subs.table(index) {
                        ids.extend(power_ids_of(&sub));
                    }
                }
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                if let Some(list) = members.get_mut(&id) {
                    list.push(char_id.clone());
                }
            }
        }
    }
    members.retain(|_, list| !list.is_empty());
    let index = Arc::new(PowerIndex { members });
    *POWER_INDEX.lock().unwrap() = Some((key, Arc::clone(&index)));
    index
}

/// 当前存档拥有的干员 id 集合。
fn owned_char_ids(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return out;
    };
    for key in keys {
        let char_id = state
            .get(&["troop", "chars", key.as_str()])
            .and_then(|value| {
                value
                    .get("charId")
                    .and_then(|id| id.as_str())
                    .map(str::to_string)
            });
        if let Some(char_id) = char_id.filter(|id| !id.is_empty()) {
            out.insert(char_id);
        }
    }
    out
}

/// 当前存档已「全员收集」的势力数（模板 GainTeamChar 的回算口径）。
fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    index
        .members
        .values()
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

/// 因本次获得该干员而「新达成全员收集」的势力数（同一势力只计一次）。
fn newly_completed_powers(state: &mut PlayerState, pkg: &Package, new_char_id: &str) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    let mut count = 0;
    for members in index.members.values() {
        if !members.iter().any(|id| id == new_char_id) {
            continue;
        }
        if members.iter().all(|id| owned.contains(id)) {
            count += 1;
        }
    }
    count
}

/// 事件推进：获得干员时，每新达成一个势力的全员收集计 1（模板 GainTeamChar）。
///
/// 语义对齐参考实现 mission/templates/char.ts 的 GainTeamChar 分支：
/// Param[0] 恒为 "0"（占位分支），真实目标是 Param[1]（guide_43=1、guide_48=3）；
/// 官方存档里 progress.target 恒为 1，因此写回时保留该形状、只改 value。
pub fn on_gain_team_char(
    state: &mut PlayerState,
    pkg: &Package,
    char_id: &str,
) -> Result<usize, RuleError> {
    let gained = newly_completed_powers(state, pkg, char_id);
    if gained <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != "GainTeamChar" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((stored_target, value)) = progress.first().copied() else {
            continue;
        };
        let cap = int_or(param_at(&meta, 1), 1).max(1);
        if value >= cap {
            continue;
        }
        let next = (value + gained).min(cap);
        if set_team_char_node(state, &meta, stored_target.max(1), next, cap)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// SUB 组链头索引：`missionGroup → 组内后缀最小的任务 id`（按内容包指针缓存）。
///
/// `sync_sub_missions` 现在每次战斗结算后都会跑一次（参考实现 onStageCleared 末尾
/// syncSubMissions），逐次扫 1208 条 Missions 会让 battleFinish 多 ~1ms；改为缓存后
/// 每次只剩 79 个组头的存在性判断。内容包热更后进程重启即刷新。
struct SubGroupIndex {
    heads: Vec<(String, String)>,
}

static SUB_GROUP_INDEX: Mutex<Option<(usize, Arc<SubGroupIndex>)>> = Mutex::new(None);

fn sub_group_index(pkg: &Package) -> Arc<SubGroupIndex> {
    let key = pkg as *const Package as usize;
    if let Some((cached, index)) = SUB_GROUP_INDEX.lock().unwrap().as_ref() {
        if *cached == key {
            return Arc::clone(index);
        }
    }
    let mut heads: Vec<(String, String)> = Vec::new();
    if let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") {
        // 组头 = 组内数字后缀最小的任务（与 ensure_group 的排序、参考实现 unlockSubGroups 一致；
        // 内容包索引按主键字典序返回，sub_10 会排在 sub_7 前面，不能直接用首个）。
        let mut best: HashMap<String, (i64, String)> = HashMap::new();
        for mission_id in keys {
            let Some(meta) = meta_of(pkg, &mission_id) else {
                continue;
            };
            if meta.ty != "SUB" || meta.mission_group.is_empty() {
                continue;
            }
            let rank = suffix_of(&mission_id);
            match best.get_mut(&meta.mission_group) {
                Some(entry) if rank < entry.0 => *entry = (rank, mission_id.clone()),
                Some(_) => {}
                None => {
                    best.insert(meta.mission_group.clone(), (rank, mission_id.clone()));
                }
            }
        }
        for (group, (_, head_id)) in best {
            heads.push((group, head_id));
        }
    }
    let index = Arc::new(SubGroupIndex { heads });
    *SUB_GROUP_INDEX.lock().unwrap() = Some((key, Arc::clone(&index)));
    index
}

/// 初始化新手 SUB 任务组，并按 unlockCondition 解锁带门槛的 SUB 组。
pub fn sync_sub_missions(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    let sub_keys = state
        .object_keys(&["mission", "missions", "SUB"])
        .unwrap_or_default();
    if sub_keys.is_empty() {
        touched += ensure_group(state, pkg, NEWBIE_SUB_GROUP)?;
    }
    let index = sub_group_index(pkg);
    for (group, head_id) in index.heads.iter() {
        if state.contains(&["mission", "missions", "SUB", head_id.as_str()]) {
            continue;
        }
        let Some(head) = meta_of(pkg, head_id) else {
            continue;
        };
        let has_group_dependency =
            load_group(pkg, group).is_some_and(|group| !group.pre_mission_group.is_empty());
        let gated = has_group_dependency
            || !head.unlock_condition.is_empty()
            || !head.pre_mission_ids.is_empty();
        if !gated {
            continue;
        }
        if !is_unlocked(state, pkg, head_id) {
            continue;
        }
        touched += ensure_group(state, pkg, group)?;
        // 参考实现 unlockSubGroups：建组后立即回算链头（链头条件可能已满足、直接可领取）。
        if refresh_mission(state, pkg, &head)? {
            touched += 1;
        }
    }
    Ok(touched)
}

// —— 重置与回算 ——

fn day_index(now: i64) -> i64 {
    (now + DAILY_RESET_OFFSET_SECS).div_euclid(86400)
}

fn week_index(now: i64) -> i64 {
    let day = day_index(now);
    // 1970-01-01 是周四（周一=0 的序号 3）。
    let weekday = (day + 3).rem_euclid(7);
    day - weekday
}

/// 周期奖励档位重建 + 点数清零（跨天/跨周）。
///
/// 官方语义（真实官服档 + 参考实现 dailyRefresh）：刷新时把 `missionRewards.rewards.<TYPE>`
/// **整表替换为当期奖励组的档位 id**（值 0），旧期档位键不保留——真实档
/// `rewards.DAILY` 恰为当期 `reward_daily_g_70` 的 10 个 id、`rewards.WEEKLY` 恰为当期
/// `reward_weekly_g_4` 的 13 个 id，没有历史期残留；旧实现只把「已有键」置 0，
/// 换期后客户端看到的里程碑列表仍是上一期的 id。
fn reset_rewards_ladder(
    state: &mut PlayerState,
    pkg: &Package,
    is_weekly: bool,
    now: i64,
) -> Result<bool, RuleError> {
    let bucket = if is_weekly { "WEEKLY" } else { "DAILY" };
    let point_field = if is_weekly {
        "weeklyPoint"
    } else {
        "dailyPoint"
    };
    let group = if is_weekly {
        weekly_reward_group(pkg, now)
    } else {
        daily_reward_group(pkg, now)
    };
    let mut changed = false;
    if state
        .get_i64(&["mission", "missionRewards", point_field])
        .unwrap_or(0)
        != 0
    {
        state.set_i64(&["mission", "missionRewards", point_field], 0)?;
        changed = true;
    }
    // 数据缺当期奖励组：不清档位表，避免把已领标记整表抹掉。
    if group.is_empty() {
        return Ok(changed);
    }
    let tiers = period_rewards_for_group(pkg, is_weekly, &group, now);
    if tiers.is_empty() {
        return Ok(changed);
    }
    let mut ladder = Map::new();
    for (_, def) in &tiers {
        ladder.insert(def.id.clone(), json!(0));
    }
    let node = Value::Object(ladder);
    let path = ["mission", "missionRewards", "rewards", bucket];
    if state.get(&path).as_ref() != Some(&node) {
        state.set_value(&path, node)?;
        changed = true;
    }
    Ok(changed)
}

/// 任务目标值（官方存档 `progress[0].target` 的口径）。
///
/// 官方 target 既不是「Param 里最大正整数」也不是「恒 1」，而是**按模板参数位**取值：
/// 用内容包 1208 条 task 的 param + 真实官服档 477 条任务节点全量对拍得出（0 差异），
/// 例如 `sub_13`（HasChar 需要 2 名干员）target=2、`sub_163`（DiyComfort 2 间房）target=2、
/// `sub_20004`（HasEquipment 4 件模组）target=4、`weekly_701`（CompleteStageAnyType 10 次）target=10。
/// 播种（SUB 组 / 周期组 / 特勤周任务）、链式推进、回算写回必须共用这一份口径，
/// 否则客户端进度条与官方显示不一致（历史实现用「最大正整数」会把 sub_163 的 target 写成 5000）。
fn target_of(meta: &MissionDef) -> i64 {
    let param = |index: usize| -> i64 { int_or(param_at(meta, index), 0) };
    let branch = param_at(meta, 0);
    let target = match meta.template.as_str() {
        // 主线任务：Param[1] 是关卡、Param[2] 是次数（分支 0 的 Param[1] 是星数）。
        "CompleteMainStage" => param(2),
        // 通关指定关卡：分支 0 与 2 的次数在 Param[2]；分支 3（演习）/4（突袭）在 Param[1]。
        "CompleteStage" => match branch {
            "3" | "4" => param(1),
            _ => param(2),
        },
        // 「任意一关达成即完成」：Param[2] 是星数门槛，target 恒 1。
        "CompleteAnyStage" => 1,
        // 活动指定关卡的通关次数或累计击杀数。
        "CompleteStageAct" | "EnemyKill" => param(2),
        // 击杀/次数类：Param[1] 是目标值。
        "CompleteStageAnyType"
        | "EnemyKillInAnyStage"
        | "CompleteCampaign"
        | "StageWithReplay"
        | "TakeOverReplay"
        | "CostAp"
        | "Rlv2SettleGame" => param(1),
        // 指定关卡单场击杀：关卡清单形态（含 '_'）时目标在 Param[2]，否则在 Param[1]。
        "StageWithEnemyKill" => {
            if param_at(meta, 1).contains('_') {
                param(2)
            } else {
                param(1)
            }
        }
        "BattleWithEnemyKill" => param(2),
        "StageWithAssistChar" | "NormalGacha" | "SquadFormation"
        | "CostETStageItem" => param(2),
        "HasEquipment" => param(3),
        // 专精分支 1 是「等级达到即完成 1 次」，target 恒 1。
        "UpgradeSpecialization" if branch == "1" => 1,
        "Rlv2PassZoneSpec" | "Rlv2CandleTimes" | "Rlv2SpZoneSteps" | "Rlv2MeetBandit"
        | "Rlv2MoveCostAp" => param(4),
        "Rlv2PassNodeSpec" => param(5),
        "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt" | "Rlv2RecruitSpecificChar"
        | "Rlv2UpgradeSpecificChar" => param(3),
        "Rlv2StageSimpleEventMore" => param(6),
        "Rlv2GainItem" if branch == "1" => param(1),
        "Rlv2ShopRecycle" => param(2),
        // GainTeamChar：官方存档 target 恒 1，真实门槛在 Param[1]（见 set_team_char_node）。
        "GainTeamChar" | "Rlv2SettleGameTimes" => 1,
        // 其余「Param[1] = 目标值」的模板族（日常/周常/特勤与养成/基建单目标）。
        "Act3d0GainPoint"
        | "Act3d0Gacha"
        | "BuyShopItem"
        | "DeliveryOrder"
        | "ManufactureItem"
        | "WorkshopSynthesis"
        | "RecoverCharBaseAp"
        | "VisitBuilding"
        | "GainIntimacy"
        | "ReceiveSocialPoint"
        | "UpgradeChar"
        | "UpgradeSkill"
        | "EvolveChar"
        | "CharIntimacy"
        | "HasChar"
        | "HasRoom"
        | "DiyComfort"
        | "SetAssistCharList"
        | "BoostPotential"
        | "UpgradePlayer"
        | "UpgradeSpecialization"
        | "AccelerateOrder"
        | "CompleteBreakReward"
        | "EditBusinessCard"
        | "ChangeSquadName"
        | "SetBuildingAssist"
        | "WorkshopExBonus"
        | "SendClue"
        | "StartInfoShare"
        | "BoostNormalGacha" => param(1),
        // 一次性模板（Param 无目标位）：target 恒 1。
        _ => 1,
    };
    target.max(1)
}

/// 新播种任务的节点：链头（无前置）state=2 可见可做，链中 state=1 隐藏。
fn seed_node(meta: &MissionDef) -> Value {
    let state = if meta.pre_mission_ids.is_empty() {
        MISSION_STATE_ACTIVE
    } else {
        MISSION_STATE_LOCKED
    };
    json!({
        "state": state,
        "progress": [{ "target": target_of(meta), "value": 0 }],
    })
}

/// 整桶重建为初始态（官方周期刷新语义：换组即替换整桶，旧组条目随之删除）。
fn reseed_group_bucket(
    state: &mut PlayerState,
    pkg: &Package,
    bucket: &str,
    mission_ids: &[String],
) -> Result<usize, RuleError> {
    let mut rebuilt = Map::new();
    let mut groups = HashSet::new();
    for id in mission_ids {
        let Some(meta) = meta_of(pkg, id) else {
            continue;
        };
        if !meta.mission_group.is_empty() {
            groups.insert(meta.mission_group.clone());
        }
        rebuilt.insert(id.clone(), seed_node(&meta));
    }
    let rebuilt = Value::Object(rebuilt);
    let changed = state.get(&["mission", "missions", bucket]).as_ref() != Some(&rebuilt);
    state.set_value(&["mission", "missions", bucket], rebuilt)?;
    // 周期任务组可以再次完成，不能保留上个周期的组完成标记。
    for group in groups {
        if state.get_i64(&["mission", "missionGroups", &group]) != Some(0) {
            state.set_i64(&["mission", "missionGroups", &group], 0)?;
        }
    }
    Ok(usize::from(changed))
}

/// 每日任务播种：换成当前周期的任务组（参考实现 dailyRefresh：删旧组、按链头状态重建）。
fn reseed_daily(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let group = daily_mission_group(pkg, now);
    if group.is_empty() {
        // 数据缺当期周期：不动存档，避免把日常任务整桶清空。
        return Ok(0);
    }
    let ids = load_group(pkg, &group)
        .map(|group| group.mission_ids)
        .unwrap_or_default();
    reseed_group_bucket(state, pkg, "DAILY", &ids)
}

/// 每周任务播种：`MissionTable.Missions` 里全部 WEEKLY 类型任务（参考实现不按组过滤）。
fn reseed_weekly(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut ids = Vec::new();
    for id in keys {
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        if meta.ty == WEEKLY_MISSION_TYPE {
            ids.push(id);
        }
    }
    reseed_group_bucket(state, pkg, WEEKLY_MISSION_TYPE, &ids)
}

/// 特勤干员任务板是否已解锁：`SpecialOperatorTable.ConstData.WeeklyTaskBoardUnlock`（实测 main_03-08）。
fn special_operator_board_unlocked(state: &mut PlayerState, pkg: &Package) -> bool {
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return true;
    };
    let Some(const_data) = root.table("ConstData") else {
        return true;
    };
    let Some(stage_id) = const_data.str("WeeklyTaskBoardUnlock") else {
        return true;
    };
    let stage_state = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    let times = state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0);
    times > 0 || stage_state >= 2
}

/// 当前生效的特勤干员周任务 id：`MissionTable.SoCharMissionGroupInfo` 按 StartTs/EndTs 过滤。
fn active_special_operator_weekly_ids(pkg: &Package, now: i64) -> Vec<String> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "SoCharMissionGroupInfo") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, "SoCharMissionGroupInfo", &key) else {
            continue;
        };
        let start = rec.i64("StartTs").unwrap_or(0);
        let end = rec.i64("EndTs").unwrap_or(i64::MAX);
        if now < start || now > end {
            continue;
        }
        let Some(list) = rec.list("MissionIds") else {
            continue;
        };
        for i in 0..list.len() {
            let Some(id) = list.str(i) else { continue };
            if meta_of(pkg, id).is_some() {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// 玩家已拥有的特勤干员 charId 集合。
///
/// 数据：`SpecialOperatorTable.OperatorBasicData` 是「特勤干员 charId → 基础数据」的字典，
/// `NodeUnlockMissionData` 的 60 条任务按 `MissionGroup`（= 特勤干员 charId）分成两组
/// （char_4195_radian 31 条 / char_4230_mcnist 29 条）。真实官服档 **两个特勤干员都没有**
/// （troop.chars 317 名干员里无 radian/mcnist），其存档也确实没有 SPECIAL_OPERATOR /
/// SPECIAL_OPERATOR_WEEKLY 两个桶 ⇒ 官方按「拥有特勤干员 + 任务板解锁」按需播种，不是登录无条件播种。
fn owned_special_operators(state: &mut PlayerState, pkg: &Package) -> HashSet<String> {
    let mut owned = HashSet::new();
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return owned;
    };
    let Some(list) = root.list("OperatorBasicData") else {
        return owned;
    };
    let mut known: HashSet<String> = HashSet::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if let Some(key) = entry.str("Key").filter(|key| !key.is_empty()) {
            known.insert(key.to_string());
        }
    }
    if known.is_empty() {
        return owned;
    }
    let Some(chars) = state.object_keys(&["troop", "chars"]) else {
        return owned;
    };
    for inst in chars {
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        if known.contains(char_id.as_str()) {
            owned.insert(char_id);
        }
    }
    owned
}

/// 特勤干员周任务播种 / 周重置（任务板未解锁时清空该桶，对齐参考实现）。
///
/// 除任务板关卡门槛外，还要求玩家确实拥有特勤干员（见 [`owned_special_operators`]）：
/// 这两个桶是特勤干员面板的一部分，未拥有任何特勤干员时官方不播种。
fn seed_special_operator_weekly(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reset: bool,
    owned: &HashSet<String>,
) -> Result<usize, RuleError> {
    if owned.is_empty() {
        return Ok(0);
    }
    if !special_operator_board_unlocked(state, pkg) {
        if state
            .get(&["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE])
            .is_some_and(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        {
            state.set_value(
                &["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE],
                json!({}),
            )?;
            return Ok(1);
        }
        return Ok(0);
    }
    let ids = active_special_operator_weekly_ids(pkg, now);
    if reset {
        return reseed_group_bucket(state, pkg, SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, &ids);
    }
    let mut touched = 0;
    for id in ids {
        if state
            .get(&[
                "mission",
                "missions",
                SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE,
                id.as_str(),
            ])
            .is_some()
        {
            continue;
        }
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        state.set_value(
            &[
                "mission",
                "missions",
                SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE,
                id.as_str(),
            ],
            seed_node(&meta),
        )?;
        touched += 1;
    }
    Ok(touched)
}

/// 特勤干员任务播种（`SpecialOperatorTable.NodeUnlockMissionData`，幂等、不覆盖已有条目）。
///
/// 只播种「任务所属特勤干员已被玩家拥有」的条目（`Value.MissionGroup` 即干员 charId）；
/// 未拥有时官方存档里没有这个桶，登录时凭空虚增 60 条会让客户端出现无主任务。
fn seed_special_operator(
    state: &mut PlayerState,
    pkg: &Package,
    owned: &HashSet<String>,
) -> Result<usize, RuleError> {
    if owned.is_empty() {
        return Ok(0);
    }
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return Ok(0);
    };
    let Some(list) = root.list(SPECIAL_OPERATOR_MISSION_FIELD) else {
        return Ok(0);
    };
    let mut touched = 0;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(id) = entry.str("Key").filter(|key| !key.is_empty()) else {
            continue;
        };
        let Some(row) = entry.table("Value") else { continue };
        let meta = meta_from_record(pkg, id, &row, Some(SPECIAL_OPERATOR_MISSION_TYPE));
        if !owned.contains(&meta.mission_group) || !conditions_met(state, pkg, &meta) {
            continue;
        }
        let phase = state_of(state, &meta.ty, id);
        if phase >= MISSION_STATE_ACTIVE {
            continue;
        }
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), 0)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 任务仅在干员已持有时开放；已确认进度不能被回算覆盖。
pub(crate) fn sync_special_training(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    let owned = owned_special_operators(state, pkg);
    if owned.is_empty() { return Ok(()) }
    seed_special_operator(state, pkg, &owned)?;
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else { return Ok(()) };
    let Some(rows) = root.list(SPECIAL_OPERATOR_MISSION_FIELD) else { return Ok(()) };
    let totals: std::collections::BTreeMap<_, _> = owned.iter()
        .map(|id| (id, crate::rlv2::training::training_progress(state, id))).collect();
    for entry in (0..rows.len()).filter_map(|i| rows.table(i)) {
        let (Some(id), Some(row)) = (entry.str("Key"), entry.table("Value")) else { continue };
        let meta = meta_from_record(pkg, id, &row, Some(SPECIAL_OPERATOR_MISSION_TYPE));
        let Some(total) = totals.get(&meta.mission_group) else { continue };
        if state_of(state, &meta.ty, id) != MISSION_STATE_ACTIVE || !conditions_met(state, pkg, &meta) {
            continue;
        }
        let target = target_of(&meta);
        let value = progress_of(state, &meta).first().map_or(0, |&(_, value)| value);
        let available = crate::special_operator::training_value(pkg, &meta.template, &meta.param, total);
        if available > value {
            set_node(state, &meta, MISSION_STATE_ACTIVE, target, available)?;
        }
    }
    Ok(())
}

pub(crate) fn special_training_completed(
    state: &mut PlayerState, pkg: &Package, char_id: &str, mission: &str,
) -> bool {
    special_operator_mission(pkg, mission).is_some_and(|meta| {
        meta.mission_group == char_id
            && state_of(state, &meta.ty, mission) >= MISSION_STATE_ACTIVE
            && progress_of(state, &meta).first().is_some_and(|&(_, actual)| actual >= target_of(&meta))
    })
}

pub(crate) fn sync_special_weekly(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let owned = owned_special_operators(state, pkg);
    seed_special_operator_weekly(state, pkg, now, false, &owned)?;
    Ok(())
}

pub(crate) fn on_rlv2_settled(
    state: &mut PlayerState, pkg: &Package, now: i64, theme: &str,
) -> Result<(), RuleError> {
    if owned_special_operators(state, pkg).is_empty() {
        return Ok(());
    }
    refresh_mission_period(state, pkg, now)?;
    sync_special_weekly(state, pkg, now)?;
    for id in active_special_operator_weekly_ids(pkg, now) {
        let Some(meta) = meta_of(pkg, &id) else { continue };
        if !(meta.template == "Rlv2SettleGameTimes"
            || (meta.template == "Rlv2SettleGame" && param_at(&meta, 2) == theme))
            || state_of(state, &meta.ty, &id) != MISSION_STATE_ACTIVE
        {
            continue;
        }
        let target = target_of(&meta);
        let value = progress_of(state, &meta).first().map_or(0, |&(_, value)| value);
        if value < target {
            set_node(state, &meta, MISSION_STATE_ACTIVE, target, value + 1)?;
        }
    }
    Ok(())
}

/// 上一次周期刷新时间（官方字段 `status.lastRefreshTs`；0 = 从未刷新）。
fn last_refresh_ts(state: &mut PlayerState) -> i64 {
    state.get_i64(&LAST_REFRESH_PATH).unwrap_or(0)
}

/// 请求边界的轻量门控；为 true 时调用方须先记周期刷新 WAL，再重建任务桶。
pub fn mission_period_due(state: &mut PlayerState, now: i64) -> bool {
    let last = last_refresh_ts(state);
    last <= 0 || day_index(last) < day_index(now)
}

/// 业务操作前的周期刷新；不更新在线时间或战斗会话密钥。
/// 与同步入口共用重置逻辑，避免同一任务组跨日时仍能领取旧进度或兑换旧点数。
pub fn refresh_mission_period(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let last = last_refresh_ts(state);
    // 导入未来存档或业务时钟回拨时，不回拨刷新锚、不清掉未来周期的进度。
    let day_due = last <= 0 || day_index(last) < day_index(now);
    let week_due = last <= 0 || week_index(last) < week_index(now);
    if !day_due && !week_due {
        return Ok(0);
    }
    let mut touched = 0;
    if day_due {
        touched += act3d0_daily::reset(state, last, now)?;
        if crate::user_profile::reset_buy_ap_daily_limit(pkg, state)? {
            touched += 1;
        }
        touched += reseed_daily(state, pkg, now)?;
        if reset_rewards_ladder(state, pkg, false, now)? {
            touched += 1;
        }
    }
    if week_due {
        let owned_so = owned_special_operators(state, pkg);
        touched += reseed_weekly(state, pkg)?;
        touched += seed_special_operator_weekly(state, pkg, now, true, &owned_so)?;
        if reset_rewards_ladder(state, pkg, true, now)? {
            touched += 1;
        }
    }
    if day_due {
        state.set_i64(&LAST_REFRESH_PATH, now)?;
        touched += 1;
    }
    Ok(touched)
}

/// 同步时除周期重置外，补齐已拥有特勤干员的任务，并维护现有新会话判定。
/// 官服存档 lastRefreshTs 可早于 lastOnlineTs=pushFlags.status；普通业务不能改后两者。
fn reset_periodic(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let mut touched = refresh_mission_period(state, pkg, now)?;
    let owned_so = owned_special_operators(state, pkg);
    touched += seed_special_operator_weekly(state, pkg, now, false, &owned_so)?;
    touched += seed_special_operator(state, pkg, &owned_so)?;
    let last_online = state.get_i64(&LAST_ONLINE_PATH).unwrap_or(0);
    if last_online <= 0 || now.saturating_sub(last_online) >= SESSION_GAP_SECONDS {
        // 新会话：lastOnlineTs 与 pushFlags.status 同时推进到本次登录时刻（官服两值相等）。
        state.set_i64(&LAST_ONLINE_PATH, now)?;
        state.set_i64(&PUSH_FLAGS_STATUS_PATH, now)?;
        touched += 1;
    }
    Ok(touched)
}

fn repair_progress(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for mission_id in ids {
            let Some(meta) = meta_of(pkg, &mission_id) else {
                continue;
            };
            let node_state = state_of(state, &bucket, &mission_id);
            let progress = progress_of(state, &meta);
            if progress.is_empty() {
                if node_state == MISSION_STATE_CLAIMED {
                    set_node(state, &meta, MISSION_STATE_CLAIMED, 1, 1)?;
                    touched += 1;
                }
                continue;
            }
            // 历史存档里有的任务把同一条 progress 复制了多份（官方是单条）。
            if progress.len() > 1 {
                let first = progress[0];
                if progress.iter().all(|entry| *entry == first) {
                    write_node(state, &meta, node_state.max(1), first.0, first.1)?;
                    touched += 1;
                }
            }
        }
    }
    Ok(touched)
}

fn refresh_active(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for mission_id in ids {
            if state_of(state, &bucket, &mission_id) != MISSION_STATE_ACTIVE {
                continue;
            }
            let Some(meta) = meta_of(pkg, &mission_id) else {
                continue;
            };
            if mainss::permanent_activity(pkg, &meta).is_some()
                || !is_unlocked(state, pkg, &mission_id)
            {
                continue;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 真正没有 MAIN 进度/完成组历史的新号，只播种表里唯一的 MAIN 根组。
/// 不硬编码任务 id；数据有多个根或根时间窗不生效时保守不播种。
fn seed_initial_main(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    if state
        .object_keys(&["mission", "missions", "MAIN"])
        .is_some_and(|ids| !ids.is_empty())
    {
        return Ok(0);
    }
    let mut roots = Vec::new();
    for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
        let Some(group) = load_group(pkg, &id) else {
            continue;
        };
        if group.ty != "MAIN" {
            continue;
        }
        if state.get_i64(&["mission", "missionGroups", &id]) == Some(1) {
            return Ok(0);
        }
        if group.pre_mission_group.is_empty() {
            roots.push((id, group));
        }
    }
    if roots.len() != 1 {
        return Ok(0);
    }
    let (id, group) = roots.pop().expect("one MAIN root");
    if (group.start_ts > 0 && now < group.start_ts)
        || (group.end_ts > 0 && now > group.end_ts)
        || group.mission_ids.is_empty()
        || group.mission_ids.iter().any(|mission_id| {
            meta_of(pkg, mission_id)
                .map(|meta| meta.ty != "MAIN" || meta.mission_group != id)
                .unwrap_or(true)
        })
    {
        return Ok(0);
    }
    let mut touched = 0;
    for mission_id in &group.mission_ids {
        let Some(meta) = meta_of(pkg, mission_id) else {
            continue;
        };
        let holding = if is_unlocked(state, pkg, mission_id) {
            MISSION_STATE_ACTIVE
        } else {
            MISSION_STATE_LOCKED
        };
        if set_node(state, &meta, holding, target_of(&meta), 0)? {
            touched += 1;
        }
        if holding == MISSION_STATE_ACTIVE {
            refresh_mission(state, pkg, &meta)?;
        }
    }
    if !state.contains(&["mission", "missionGroups", &id]) {
        state.set_i64(&["mission", "missionGroups", &id], 0)?;
    }
    Ok(touched)
}

/// 登录/同步时刷新：重置、修复、SUB 解锁、进行中任务回算。
pub fn refresh_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let mut touched = reset_periodic(state, pkg, now)?;
    touched += repair_progress(state, pkg)?;
    touched += repair_completed_groups(state, pkg)?;
    touched += seed_initial_main(state, pkg, now)?;
    // 组头索引已有缓存；每次刷新都复核，才能修复导入档或新满足的关卡/前置条件。
    touched += sync_sub_missions(state, pkg)?;
    touched += unlock_ready_missions(state, pkg)?;
    touched += refresh_active(state, pkg)?;
    touched += guide_v3::refresh(state, pkg, now)?;
    Ok(touched)
}

pub(crate) fn on_newcomer_unlock(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if stage_id == crate::open_server::v3::UNLOCK_STAGE {
        crate::open_server::v3::refresh_daily(state, pkg, now)?;
        guide_v3::refresh(state, pkg, now)?;
    }
    Ok(())
}

/// 主线任务没有显式 PreMissionIds，按官方编号推进下一条。
/// SUB / DAILY / WEEKLY 的图依赖由 unlock_ready_missions 处理，不能用后缀近似。
fn next_mission_id(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> Option<String> {
    let current = meta_of(pkg, mission_id)?;
    if current.ty != "MAIN" {
        return None;
    }
    let (prefix, tail) = mission_id.rsplit_once('_')?;
    let number = tail.parse::<i64>().ok()?;
    let candidate = format!("{prefix}_{}", number.checked_add(1)?);
    let meta = meta_of(pkg, &candidate)?;
    if meta.ty != current.ty {
        return None;
    }
    // 只有还没开始的下一任务才推进；已在进行中（或已领取）的任务保持原状。
    let candidate_state = state_of(state, &meta.ty, &candidate);
    if candidate_state != MISSION_STATE_LOCKED && candidate_state != 0 {
        return None;
    }
    if !is_unlocked(state, pkg, &candidate) {
        return None;
    }
    Some(candidate)
}

/// 战斗结算上下文（live 结算与 WAL 重放共用；字段全部来自 battleStart 凭证 + 战报）。
#[derive(Debug, Clone, Default)]
pub struct BattleMissionCtx {
    pub stage_id: String,
    pub complete_state: i64,
    pub kills: i64,
    pub is_practice: bool,
    pub is_replay: bool,
    pub assist_friend: bool,
    pub auto_replay_cancelled: bool,
    pub campaign: bool,
    pub complete_times: i64,
}

/// 战斗开战事件：消耗理智类任务（CostAp 分支 0，按实际扣除理智累加）。
pub fn on_cost_ap(state: &mut PlayerState, pkg: &Package, ap: i64) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CostAp", ap)
}

/// 事件：DIY 房间布置（`DiyComfort`）。
///
/// 内容包参数两种形状：`[0, 目标房间数, 舒适度阈值]` 与 `[1, 宿舍总氛围值目标]`。
/// 两分支均按已建成宿舍快照回算，不能把同一房间反复保存视为新增宿舍或新增氛围值。
pub fn on_diy_comfort(
    state: &mut PlayerState,
    pkg: &Package,
    _comfort: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != "DiyComfort" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((_, value)) = progress.first().copied() else {
            continue;
        };
        let current = diy_comfort_value(state, &meta);
        if current < 0 {
            continue;
        }
        // 与其它状态回算保持一致：保留历史最高值及超过目标的真实总氛围值。
        let target = target_of(&meta);
        let next = value.max(current);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件：专精等级结算（`UpgradeSpecialization`）。
///
/// 分支 0 每次结算 +1；分支 1 仅在结算后的等级 >= Param[1] 时 +1。
pub fn on_upgrade_specialization(
    state: &mut PlayerState,
    pkg: &Package,
    level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSpecialization", "0", 1)?;
    if level > 0 {
        touched += add_progress_where(state, pkg, "UpgradeSpecialization", 1, &|meta| {
            param_at(meta, 0) == "1" && level >= int_or(param_at(meta, 1), 1)
        })?;
    }
    Ok(touched)
}

/// 事件：加速订单（`AccelerateOrder`，每次成功加速 +1）。
pub fn on_accelerate_order(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "AccelerateOrder", 1)
}

/// 事件：开启情报分享（`StartInfoShare`，每次 +1）。
pub fn on_start_info_share(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress(state, pkg, "StartInfoShare", 1)?
        + advance_collection_branch(state, pkg, now, "StartInfoShare", "1", 1)?)
}

/// 事件：加工站产出副产物（`WorkshopExBonus`，每次触发副产物 +1）。
pub fn on_workshop_ex_bonus(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "WorkshopExBonus", 1)
}

/// 事件：领取全部剿灭突破奖励（`CompleteBreakReward`）。
pub fn on_complete_break_reward(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CompleteBreakReward", 1)
}

/// 战斗结算后推进任务（关卡通关 / 助战 / 代理 / 接管 / 剿灭 / 击杀类模板）。
///
/// 语义对齐内容包 `mission_table` 参数位与参考实现 mission/templates/stage.ts：
/// 模板分支由 Param[0] 决定，目标位统一取 [`target_of`]；命中后按「单场最大值」或
/// 「累计 +1/本场数量」推进。事件累加不夹到 target（真实档存在 value > target 的超额样本）。
pub fn on_battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &BattleMissionCtx,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if !ctx.is_practice
        && matches!(ctx.complete_state, 2 | 3)
        && ctx.stage_id.starts_with("act13d5_")
    {
        touched += update_act13d5_missions(state, pkg, now, Some(ctx))?;
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(touched);
    };
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.mission_group == act3d0_daily::GROUP
            || mainss::permanent_activity(pkg, &meta).is_some()
        {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        if progress.is_empty() {
            continue;
        }
        let (cur_target, cur_value) = progress[0];
        let branch = param_at(&meta, 0).to_string();
        // 演习没有真实通关/击杀/代理收益，只推进明确要求演习的任务。
        if ctx.is_practice && !(meta.template == "CompleteStage" && branch == "3") {
            continue;
        }
        // 命中则返回本场增量（0 = 只按单场最大值推进，见 max_only_template）。
        let hit: Option<i64> = match meta.template.as_str() {
            // 分支 0：指定关卡列表内三星通关各计 1。
            "CompleteStage" if branch == "0" => {
                let joined = param_at(&meta, 1);
                if ctx.complete_state >= 2 && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 2：任意关卡通关状态达到 Param[1] 各计 1。
            "CompleteStage" if branch == "2" => {
                if ctx.complete_state >= int_or(param_at(&meta, 1), 2) {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 3：演习三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "3" => {
                if ctx.is_practice && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 4：突袭关（#f#）三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "4" => {
                if ctx.stage_id.contains("#f#") && ctx.complete_state >= 3 {
                    Some(1)
                } else {
                    None
                }
            }
            // 文件主线：指定关卡通关（Param[1] 关卡、Param[2] 次数）。
            "CompleteMainStage" => {
                if param_at(&meta, 1) == ctx.stage_id && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            "CompleteAnyStage" => {
                let joined = param_at(&meta, 1);
                let need = int_or(param_at(&meta, 2), 2);
                if ctx.complete_state >= need && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(1)
                } else {
                    None
                }
            }
            // 任意关卡达到 Param[2] 星通关，累计 Param[1] 次。
            "CompleteStageAnyType" => {
                if ctx.complete_state >= int_or(param_at(&meta, 2), 2) {
                    Some(1)
                } else {
                    None
                }
            }
            // 携带助战干员通关（Param[2] 目标场次）。
            "StageWithAssistChar" => {
                if ctx.complete_state >= 2 && ctx.assist_friend {
                    Some(1)
                } else {
                    None
                }
            }
            // 代理作战（isReplay）。
            "StageWithReplay" => {
                if ctx.is_replay {
                    Some(1)
                } else {
                    None
                }
            }
            // 手动接管代理作战（战报 autoReplayCancelled）。
            "TakeOverReplay" => {
                if ctx.auto_replay_cancelled {
                    Some(1)
                } else {
                    None
                }
            }
            // 剿灭作战通关（stageType = CAMPAIGN）。
            "CompleteCampaign" => {
                if ctx.campaign && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            // 单场击杀：进度 = 历史单场最大击杀（两种数据形状：Param=[0,击杀数] 任意关，
            // 或 Param=[0,关卡列表(^),击杀数] 指定关）。
            "StageWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                let hit = if joined.contains('_') {
                    joined.split('^').any(|one| one == ctx.stage_id)
                } else {
                    true
                };
                if hit {
                    Some(0)
                } else {
                    None
                }
            }
            // 指定关卡单场击杀（Param=[0, 关卡列表(^), 目标击杀]；进度取单场最大值）。
            "BattleWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                if joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(0)
                } else {
                    None
                }
            }
            // 任意关卡累计击杀：门槛是 Param[2] 星通关，按本场击杀累加。
            "EnemyKillInAnyStage" => {
                if ctx.complete_state >= int_or(param_at(&meta, 2), 2) {
                    Some(ctx.kills)
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(delta) = hit else { continue };
        // 单场最大值模板（StageWithEnemyKill/BattleWithEnemyKill）由 kills 覆盖式推进；
        // 其余模板按本场增量累加（0 增量 = 未命中，跳过）。
        let value = if max_only_template(&meta.template) {
            ctx.kills.max(cur_value)
        } else {
            if delta <= 0 {
                continue;
            }
            cur_value.saturating_add(delta)
        };
        let target = target_of(&meta).max(1);
        let value = value.max(0);
        if value == cur_value && target == cur_target {
            continue;
        }
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, value)? {
            touched += 1;
        }
    }
    if ctx.complete_state >= 2 && !ctx.is_practice {
        // 关卡通关后：① 解锁 unlockCondition=StageCondition 的链中任务；② 解锁带关卡
        // 门槛的 SUB 新手任务组（参考实现 onStageCleared 末尾 syncSubMissions 同义）。
        touched += unlock_ready_missions(state, pkg)?;
        touched += sync_sub_missions(state, pkg)?;
    }
    Ok(touched)
}

pub(crate) fn on_act3d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    clears: i64,
    net_tickets_spent: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "CompleteStageAct", clears, &|meta| {
        act3d0_daily::stage_matches(meta, stage_id, now)
    })?;
    act3d0_daily::advance(state, pkg, now, "CostETStageItem", net_tickets_spent, &|meta| {
        param_at(meta, 1) == "et_ObsidianPass"
    })?;
    Ok(())
}

pub(crate) fn on_act3d0_enemy_kills(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kills: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "StageWithEnemyKill", kills, &|meta| {
        param_at(meta, 0) == "1"
    })?;
    Ok(())
}

pub(crate) fn on_act3d0_draw(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0Gacha", count, &|_| true)?;
    Ok(())
}

pub(crate) fn on_act3d0_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "NormalGacha", 1, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 1) == "-1"
    })?;
    Ok(())
}

pub(crate) fn on_collection_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    collection::advance(state, pkg, now, "NormalGacha", 1, |params| {
        params.first().is_some_and(|branch| branch == "0")
            && params.get(1).is_some_and(|tag| tag == "-1")
    })?;
    Ok(())
}

pub(crate) fn on_collection_dorm_entry(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    advance_collection_branch(state, pkg, now, "RecoverCharBaseAp", "0", count)
}

pub(crate) fn on_collection_char_training(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gold: i64,
    exp: i64,
) -> Result<(), RuleError> {
    advance_collection_branch(state, pkg, now, "CostGoldPlus", "0", gold)?;
    advance_collection_branch(state, pkg, now, "UpgradeChar", "2", exp)?;
    Ok(())
}

pub(crate) struct CollectionBattle<'a> {
    pub stage_id: &'a str,
    pub started_at: i64,
    pub ap_spent: i64,
    pub rank: i64,
    pub kills: i64,
    pub campaign: bool,
    pub squad: &'a Value,
}

pub(crate) fn on_collection_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: &CollectionBattle<'_>,
) -> Result<(), RuleError> {
    if battle.rank >= 2
        && matches!(battle.stage_id, "main_00-11" | "main_01-10")
        && collection::needs_refresh(state, pkg, now)
    {
        collection::refresh(state, pkg, now)?;
    }
    advance_collection_branch(state, pkg, now, "CostAp", "0", battle.ap_spent)?;
    if battle.campaign {
        advance_collection_branch(state, pkg, now, "CompleteCampaign", "1", battle.kills)?;
    }
    advance_collection_branch(state, pkg, now, "StageWithEnemyKill", "1", battle.kills)?;
    if battle.rank < 2 {
        return Ok(());
    }
    let rank_at = |params: &[String], index: usize| {
        params.get(index).and_then(|value| value.parse::<i64>().ok()).unwrap_or(2)
    };
    collection::advance(state, pkg, now, "CompleteStageAnyType", 1, |params| {
        params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 2)
    })?;
    advance_collection_branch(state, pkg, now, "CompleteStageOrCampaign", "0", 1)?;
    collection::advance(state, pkg, now, "EnemyKillInAnyStage", battle.kills, |params| {
        params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 2)
    })?;
    let stage = crate::battle::stage_record_at(pkg, battle.stage_id, battle.started_at);
    let stage_type = stage.as_ref().and_then(|row| {
        row.str("StageType").or_else(|| {
            pkg.enum_name("enum__Torappu_StageType", row.i64("StageType")?)
        })
    });
    if stage_type == Some("MAIN") && stage.as_ref().and_then(|row| row.i64("ApCost")).unwrap_or(0) > 0 {
        collection::advance(state, pkg, now, "CompleteMainStage", 1, |params| {
            params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 1)
        })?;
    }
    if stage_type == Some("DAILY") && battle.stage_id.starts_with("wk_") {
        collection::advance(state, pkg, now, "CompleteDailyStage", 1, |params| {
            params.first().is_some_and(|branch| branch == "1")
                && params.get(1).is_some_and(|category| category == "MATERIAL")
        })?;
    }
    if matches!(stage_type, Some("MAIN" | "SUB" | "ACTIVITY" | "DAILY")) {
        let squad_chars = crate::battle::squad_char_stats(state, battle.squad);
        collection::advance(state, pkg, now, "BattleFinishWithChar", 1, |params| {
            params.first().is_some_and(|branch| branch == "0")
                && params.get(1).is_some_and(|id| squad_chars.iter().any(|(char_id, _, _)| char_id == id))
                && battle.rank >= rank_at(params, 3)
        })?;
    }
    Ok(())
}

pub(crate) fn on_act3d0_obsidian_gain(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0GainPoint", count, &|_| true)?;
    Ok(())
}

/// 按显式任务图与关卡门槛解锁所有已播种的后继（支持分叉和多个前置）。
///
/// `sub_86` 同时解锁 `sub_87..93`，`sub_7` 解锁 `sub_9` 而非 `sub_8`。
/// 后缀只用于主线的隐式顺序；激活时保留既有进度，再从存档回算。
fn unlock_ready_missions(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    for bucket in buckets {
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for mission_id in ids {
            if state_of(state, &bucket, &mission_id) != MISSION_STATE_LOCKED {
                continue;
            }
            let Some(meta) = meta_of(pkg, &mission_id) else {
                continue;
            };
            let has_group_dependency = load_group(pkg, &meta.mission_group)
                .is_some_and(|group| !group.pre_mission_group.is_empty());
            if meta.ty != bucket
                || mainss::permanent_activity(pkg, &meta).is_some()
                || (meta.pre_mission_ids.is_empty()
                    && meta.unlock_condition.is_empty()
                    && meta.ty != "SUB"
                    && !has_group_dependency)
                || !is_unlocked(state, pkg, &mission_id)
            {
                continue;
            }
            let progress = progress_of(state, &meta);
            let target = progress
                .first()
                .map(|(t, _)| *t)
                .unwrap_or_else(|| target_of(&meta));
            let value = progress.first().map(|(_, v)| *v).unwrap_or(0);
            if write_node(state, &meta, MISSION_STATE_ACTIVE, target.max(1), value)? {
                touched += 1;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 进度按「单场最大值」而不是累加的模板。
fn max_only_template(template: &str) -> bool {
    matches!(template, "StageWithEnemyKill" | "BattleWithEnemyKill")
}

/// 活动任务定义：桶名使用 ACTIVITY，而非 MissionData.Type 的内部枚举。
fn activity_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let root = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let list = root.list(ACTIVITY_MISSION_FIELD)?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Id") != Some(mission_id) {
            continue;
        }
        let mut meta = meta_from_record(pkg, mission_id, &entry, Some(ACTIVITY_MISSION_TYPE));
        meta.rewards = rewards_of(pkg, &entry);
        return Some(meta);
    }
    None
}

pub(crate) fn activity_missions_for_group(pkg: &Package, group_id: &str) -> Vec<MissionDef> {
    let Some(list) = pkg
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list(ACTIVITY_MISSION_FIELD))
    else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|index| list.table(index))
        .filter(|row| row.str("MissionGroup") == Some(group_id))
        .filter_map(|row| {
            let id = row.str("Id")?;
            let mut meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            meta.rewards = rewards_of(pkg, &row);
            Some(meta)
        })
        .collect()
}

pub(crate) fn activity_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let root = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let groups = root.list("MissionGroup")?;
    for index in 0..groups.len() {
        let Some(group) = groups.table(index) else {
            continue;
        };
        if group.str("Id") != Some(group_id) {
            continue;
        }
        return Some(GroupDef {
            ty: ACTIVITY_MISSION_TYPE.to_string(),
            pre_mission_group: group.str("PreMissionGroup").unwrap_or("").to_string(),
            mission_ids: str_list(&group, "MissionIds"),
            rewards: rewards_of(pkg, &group),
            start_ts: group.i64("StartTs").unwrap_or(-1),
            end_ts: group.i64("EndTs").unwrap_or(-1),
        });
    }
    None
}

pub(crate) fn activity_missions(
    pkg: &Package,
    group_id: &str,
) -> Option<(GroupDef, Vec<MissionDef>)> {
    let group = activity_group(pkg, group_id)?;
    let rows = pkg
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
        .list(ACTIVITY_MISSION_FIELD)?;
    let missions = (0..rows.len())
        .filter_map(|index| rows.table(index))
        .filter(|row| row.str("MissionGroup") == Some(group_id))
        .filter_map(|row| {
            let id = row.str("Id")?;
            if !group.mission_ids.iter().any(|member| member == id) {
                return None;
            }
            let mut meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            meta.rewards = rewards_of(pkg, &row);
            Some(meta)
        })
        .collect();
    Some((group, missions))
}

/// 更新自动领奖任务，返回本次是否首次达到领奖条件。
pub(crate) fn advance_auto_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    meta: &MissionDef,
    target: i64,
    delta: i64,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !group_unlocked(state, group)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| *value);
    let value = saved.max(0).saturating_add(delta);
    let complete = delta > 0 && value >= target;
    let node_state = if complete {
        MISSION_STATE_CLAIMED
    } else {
        MISSION_STATE_ACTIVE
    };
    write_node(state, meta, node_state, target, value)?;
    Ok(complete)
}

pub(crate) fn complete_rewardless_activity_group(
    state: &mut PlayerState,
    group_id: &str,
    group: &GroupDef,
) -> Result<(), RuleError> {
    if group.rewards.is_empty()
        && !group.mission_ids.is_empty()
        && group
            .mission_ids
            .iter()
            .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    }
    Ok(())
}

pub(crate) fn refresh_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    update_act13d5_missions(state, pkg, now, None)
}

fn update_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: Option<&BattleMissionCtx>,
) -> Result<usize, RuleError> {
    let Some(edition) = crate::act13d5::edition_at(pkg, now, battle.is_none()) else {
        return Ok(0);
    };
    if !crate::act13d5::unlocked(state) {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, edition) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let Some(list) = pkg
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list(ACTIVITY_MISSION_FIELD))
    else {
        return Ok(0);
    };
    let mut touched = 0;
    for row in (0..list.len()).filter_map(|index| list.table(index)) {
        if row.str("MissionGroup") != Some(edition) {
            continue;
        }
        let Some(id) = row.str("Id") else {
            continue;
        };
        if group.mission_ids.iter().any(|mission_id| mission_id == id) {
            let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            touched += usize::from(update_act13d5_mission(state, pkg, &meta, battle)?);
        }
    }
    Ok(touched)
}

fn update_act13d5_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BattleMissionCtx>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| *value);
    let stages = param_at(meta, 1);
    let battle = battle.filter(|ctx| stages.split('^').any(|id| id == ctx.stage_id));
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        // 复刻继承关卡存档，场外活动专区从本期战报累计。
        ("CompleteStageAct", "1") => {
            let required = int_or(param_at(meta, 3), 2);
            let cleared = battle.is_some_and(|ctx| ctx.complete_state >= required);
            saved.saturating_add(i64::from(cleared))
        }
        ("EnemyKill", "0") => saved.saturating_add(battle.map_or(0, |ctx| ctx.kills)),
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
}

fn activity_reward_window_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> bool {
    if !group.mission_ids.iter().any(|id| id == &meta.id) || !group_unlocked(state, group) {
        return false;
    }
    if meta.mission_group == crate::default_activity::ID {
        return crate::default_activity::rewarding(pkg, now)
            && crate::default_activity::entered(state);
    }
    if crate::act13d5::is_edition(&meta.mission_group) {
        return crate::act13d5::unlocked(state)
            && crate::act13d5::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if act19side::is_edition(&meta.mission_group) {
        return crate::act19side::entered(state)
            && crate::act19side::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if crate::act9d0::is_activity(pkg, &meta.mission_group)
        && !crate::act9d0::custom_edition(&meta.mission_group)
    {
        return crate::act9d0::rewarding(pkg, &meta.mission_group, now)
            && crate::act9d0::entered(state, pkg, &meta.mission_group);
    }
    // 参考实现 activityId 精确匹配 MissionGroup.Id；不按 id 前缀猜测活动归属。
    let Some(activity) = pkg.record(ACTIVITY_TABLE, "BasicInfo", &meta.mission_group) else {
        return false;
    };
    let Some(start) = activity.i64("StartTime") else {
        return false;
    };
    let Some(reward_end) = activity.i64("RewardEndTime") else {
        return false;
    };
    // 活动玩法 EndTime 之后仍可能领奖；只以官方奖励截止时间裁决。
    start >= 0 && reward_end >= start && now >= start && now <= reward_end
}

pub(crate) struct DeepSeaBattleMissionCtx<'a> {
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub is_practice: bool,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
    pub tech_tree_ids: &'a [String],
    pub tech_recorded: bool,
    pub compass_gain: i64,
}

fn deepsea_mission_group(activity_id: &str) -> Option<&'static str> {
    match activity_id {
        DEEPSEA_ORIGINAL | DEEPSEA_RETRO => Some(DEEPSEA_ORIGINAL),
        DEEPSEA_RERUN => Some(DEEPSEA_RERUN),
        _ => None,
    }
}

fn deepsea_mission_target(meta: &MissionDef) -> Option<i64> {
    let param = |index| param_at(meta, index);
    match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0")
        | ("CompleteStageWithTechTree", "0")
        | ("CompleteStageCondition", "8" | "10" | "11" | "14" | "15") => Some(1),
        ("CompleteStageAct", "0" | "1") | ("ActivityCoinGain", "0") => param(2).parse().ok(),
        ("StageWithCondition", "0") => param(3).parse().ok(),
        _ => None,
    }
    .filter(|target| *target > 0)
}

/// 首开与复刻使用各自的任务 id；插曲地图的宝箱继续引用首开的任务。
pub(crate) fn deepsea_mission_ready(
    state: &mut PlayerState,
    pkg: &Package,
    activity_id: &str,
    mission_id: &str,
) -> bool {
    let Some(group_id) = deepsea_mission_group(activity_id) else {
        return false;
    };
    let Some(meta) = activity_mission(pkg, mission_id) else {
        return false;
    };
    if meta.mission_group != group_id || !conditions_met(state, pkg, &meta) {
        return false;
    }
    state_of(state, &meta.ty, mission_id) == MISSION_STATE_CLAIMED
        || progress_full(state, &meta)
        || (meta.template == "CompleteAnyStage" && evaluate_value(state, pkg, &meta) >= 1)
}

fn update_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    mut advance: impl FnMut(&MissionDef) -> i64,
) -> Result<usize, RuleError> {
    let Some(group_id) = deepsea_mission_group(activity_id) else {
        return Ok(0);
    };
    let in_window = if activity_id == DEEPSEA_RETRO {
        pkg.record("retro_table", "RetroActList", activity_id)
            .and_then(|act| act.i64("StartTime"))
            .is_some_and(|start| start >= 0 && now >= start)
    } else {
        pkg.record(ACTIVITY_TABLE, "BasicInfo", activity_id)
            .is_some_and(|act| {
                matches!((act.i64("StartTime"), act.i64("EndTime")),
                    (Some(start), Some(end)) if start >= 0 && start <= now && now <= end)
            })
    };
    if !in_window {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, group_id) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let Some(rows) = pkg
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list(ACTIVITY_MISSION_FIELD))
    else {
        return Ok(0);
    };
    let mut touched = 0;
    for row in (0..rows.len()).filter_map(|index| rows.table(index)) {
        let Some(id) = row.str("Id") else {
            continue;
        };
        if row.str("MissionGroup") != Some(group_id)
            || !group.mission_ids.iter().any(|mission_id| mission_id == id)
            || state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED
        {
            continue;
        }
        let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
        if (activity_id == DEEPSEA_RETRO && meta.template == "ActivityCoinGain")
            || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let Some(target) = deepsea_mission_target(&meta) else {
            continue;
        };
        let current = progress_of(state, &meta).first().map_or(0, |&(_, value)| value);
        let value = if meta.template == "CompleteAnyStage" {
            current.max(evaluate_value(state, pkg, &meta))
        } else {
            current.saturating_add(advance(&meta))
        };
        touched += usize::from(write_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?);
    }
    Ok(touched)
}

pub(crate) fn refresh_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<usize, RuleError> {
    update_deepsea_missions(state, pkg, now, activity_id, |_| 0)
}

fn deepsea_coin_progress(meta: &MissionDef, activity_id: &str, item_id: &str, count: i64) -> i64 {
    if meta.template == "ActivityCoinGain"
        && param_at(meta, 0) == "0"
        && param_at(meta, 1) == activity_id
        && param_at(meta, 3) == item_id
    {
        return count.max(0);
    }
    0
}

pub(crate) fn on_deepsea_coin_gain(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if activity_id != DEEPSEA_ORIGINAL || count <= 0 || item_id != DEEPSEA_COMPASS {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, activity_id, |meta| {
        deepsea_coin_progress(meta, activity_id, item_id, count)
    })
}

fn deepsea_stat_count(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
        .max(0)
}

pub(crate) fn activity_battle_event_count(extra: &Value, enemies: &Value, unit: &str, event: &str) -> i64 {
    if let Some(value) = extra.get(format!("SIMPLE,{unit},{event}")) {
        return deepsea_stat_count(value);
    }
    if event != "killed" {
        return 0;
    }
    // 战报缺少自定义击杀事件时，按同一敌人的有效死亡数回算。
    enemies
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let key = entry.get("Key")?;
            if key["enemyId"].as_str() != Some(unit)
                || !matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
                || key["isInvalidKilled"].as_bool() == Some(true)
                || deepsea_stat_count(&key["isInvalidKilled"]) != 0
            {
                return None;
            }
            Some(deepsea_stat_count(&entry["Value"]))
        })
        .fold(0, i64::saturating_add)
}

fn activity_stage_condition(meta: &MissionDef, extra_info: &Value) -> bool {
    let Some(info) = extra_info.as_object() else {
        return false;
    };
    let param = |index| param_at(meta, index);
    let limit = |index| param(index).parse::<i64>().ok().filter(|value| *value >= 0);
    let sum_matching = |stat: &str| {
        info.iter()
            .filter(|(key, _)| key.contains(stat))
            .map(|(_, value)| deepsea_stat_count(value))
            .fold(0i64, i64::saturating_add)
    };
    match param(0) {
        "8" => limit(5).is_some_and(|need| {
            info.iter().any(|(key, value)| {
                key.contains(param(3))
                    && key.contains(param(4))
                    && deepsea_stat_count(value) >= need
            })
        }),
        "10" => limit(4).is_some_and(|need| sum_matching(param(3)) >= need),
        "11" => limit(4).is_some_and(|max| sum_matching(param(3)) <= max),
        "14" => limit(3).is_some_and(|need| {
            info.keys().filter(|key| key.contains(param(4))).count() >= need as usize
        }),
        "15" => limit(3).is_some_and(|max| sum_matching(param(4)) <= max),
        _ => false,
    }
}

fn deepsea_battle_progress(meta: &MissionDef, ctx: &DeepSeaBattleMissionCtx<'_>) -> i64 {
    let param = |index| param_at(meta, index);
    let reaches = |index| param(index).parse().is_ok_and(|gate: i64| ctx.complete_state >= gate);
    let stage_matches = |index| param(index).split('^').any(|stage| stage == ctx.stage_id);
    match (meta.template.as_str(), param(0)) {
        ("CompleteStageAct", "0") => i64::from(stage_matches(1)),
        ("CompleteStageAct", "1") => i64::from(stage_matches(1) && reaches(3)),
        ("StageWithCondition", "0") if stage_matches(1) => ctx
            .enemy_stats
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                let key = &row["Key"];
                key["enemyId"].as_str() == Some(param(2))
                    && key["counterType"].as_str() == Some("HP_ZERO")
            })
            .map(|row| deepsea_stat_count(&row["Value"]))
            .fold(0i64, i64::saturating_add),
        ("CompleteStageCondition", _) if stage_matches(2) && reaches(1) => {
            i64::from(activity_stage_condition(meta, ctx.extra_info))
        }
        ("CompleteStageWithTechTree", "0") if ctx.tech_recorded && stage_matches(2) && reaches(1) => {
            let equipped = param(3)
                .split(';')
                .filter(|tech| ctx.tech_tree_ids.iter().any(|id| id.as_str() == *tech))
                .count();
            i64::from(param(4).parse().is_ok_and(|max: usize| equipped <= max))
        }
        ("ActivityCoinGain", "0") => {
            deepsea_coin_progress(meta, ctx.activity_id, DEEPSEA_COMPASS, ctx.compass_gain)
        }
        _ => 0,
    }
}

pub(crate) fn on_deepsea_battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &DeepSeaBattleMissionCtx<'_>,
) -> Result<usize, RuleError> {
    if ctx.is_practice || ctx.complete_state < 2 {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, ctx.activity_id, |meta| {
        deepsea_battle_progress(meta, ctx)
    })
}

/// 特勤干员任务：SpecialOperatorTable.NodeUnlockMissionData 以任务 id 为键（dict）。
fn special_operator_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let root = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS)?;
    let list = root.list(SPECIAL_OPERATOR_MISSION_FIELD)?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Key") == Some(mission_id) {
            let value = entry.table("Value")?;
            return Some(meta_from_record(
                pkg,
                mission_id,
                &value,
                Some(SPECIAL_OPERATOR_MISSION_TYPE),
            ));
        }
    }
    None
}

/// 活动任务的枢纽币同步（对齐参考实现 arkhubSyncMissionCoin）。
///
/// 领取奖励含 `act1arkhub_token_seal` 时，同步累加 `activity.ARK_HUB.act1arkhub.coin`
/// 与 `tshop.shop_act1arkhub.coin`（仅当存档里已有该子树时才写，避免凭空造活动状态）。
fn sync_arkhub_mission_coin(
    state: &mut PlayerState,
    rewards: &[RewardBundle],
) -> Result<(), RuleError> {
    let Some(seal) = rewards
        .iter()
        .find(|reward| reward.id == ARKHUB_MISSION_COIN_ITEM && reward.count > 0)
    else {
        return Ok(());
    };
    let paths: [&[&str]; 2] = [
        &["activity", "ARK_HUB", "act1arkhub", "coin"],
        &["tshop", "shop_act1arkhub", "coin"],
    ];
    for path in paths {
        if !state.contains(&path) {
            continue;
        }
        let current = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, current.saturating_add(seal.count))?;
    }
    Ok(())
}
/// 领取「不在 mission_table 里」的两类任务（对齐参考实现 confirmMission 的兜底分支）。
///
/// - 特勤干员任务（SpecialOperatorTable.NodeUnlockMissionData）：确认只把存档条目置为
///   已领取（state=3），不发奖励——节点解锁由客户端 SpecialOperatorUnlockNode 驱动，
///   任务本身没有 rewards 字段；
/// - 活动任务（ActivityTable.MissionData，如 1arkhubActivity_* / 53sideActivity_*）：
///   发 MissionData.Rewards 并置 state=3；已领取时静默返回（state=3 兼作防重复标记，
///   与 mission_table 任务一致）。
///
/// 两者都必须有已接取的存档节点、非空满进度，并通过表中前置/关卡条件。
/// 本模块不为缺少事件源的活动伪造进度，也不凭一个已知任务 id 创建已领取节点。
fn confirm_data_only_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    if let Some(meta) = special_operator_mission(pkg, mission_id) {
        if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
            || !special_training_completed(state, pkg, &meta.mission_group, mission_id)
            || !conditions_met(state, pkg, &meta)
            || !owned_special_operators(state, pkg).contains(&meta.mission_group)
        {
            return Ok(());
        }
        let key = [
            "mission",
            "missions",
            SPECIAL_OPERATOR_MISSION_TYPE,
            mission_id,
            "state",
        ];
        state.set_i64(&key, MISSION_STATE_CLAIMED)?;
        out.changed = true;
        return Ok(());
    }
    let Some(meta) = activity_mission(pkg, mission_id) else {
        return Ok(());
    };
    if matches!(
        meta.mission_group.as_str(),
        "act13side" | "act13sre" | crate::mainline_bp::ID
    ) {
        return Ok(());
    }
    let Some(group) = activity_group(pkg, &meta.mission_group) else {
        return Ok(());
    };
    confirm_loaded_activity_mission(state, pkg, now, &meta, &group, out, v2)
}

fn confirm_loaded_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    if crate::autochess::data::is_legacy_activity(&meta.mission_group) {
        let granted = crate::autochess::confirm_legacy_missions(
            state, pkg, &meta.mission_group, now, ActivityClaim::Single(&meta.id),
        )?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed |= granted.changed;
        return Ok(());
    }
    if matches!(meta.mission_group.as_str(), crate::act5d0::ORIGINAL | crate::act5d0::RERUN) {
        return act5d0::claim(state, pkg, now, meta, group, out);
    }
    if meta.mission_group == main_buff::ID {
        return main_buff::claim_one(state, pkg, now, meta, group, out);
    }
    if meta.mission_group == crate::halfidle::ID {
        return halfidle::claim_one(state, pkg, now, meta, group, out);
    }
    if collection::is_activity(pkg, &meta.mission_group) {
        return collection::confirm_mission(state, pkg, now, meta, out);
    }
    if crate::boss_rush::is_activity(pkg, &meta.mission_group) {
        return boss_rush::confirm_mission(state, pkg, now, meta, group, out);
    }
    let generic_act9d0 = crate::act9d0::is_activity(pkg, &meta.mission_group)
        && !crate::act9d0::custom_edition(&meta.mission_group);
    if generic_act9d0 && activity_reward_window_open(state, pkg, now, meta, group) {
        let playing = crate::act9d0::playing(pkg, &meta.mission_group, now);
        out.changed |= act9d0::update_mission(state, pkg, meta, playing, None)?;
    }
    if crate::multiplay_v3::is_activity(pkg, &meta.mission_group) {
        return multiplay_v3::confirm_mission(state, pkg, now, meta, group, out, v2);
    }
    if meta.mission_group == crate::multiplay::ID {
        return multiplay::claim_one(state, pkg, now, meta, group, out, v2);
    }
    let is_multiplay_verify2 = meta.mission_group == crate::multiplay_verify2::ID;
    if is_multiplay_verify2 {
        if !multiplay_verify2::available(state, pkg, now)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        let Some(changed) = multiplay_verify2::update_mission(state, pkg, meta)? else {
            return Ok(());
        };
        out.changed |= changed;
    }
    if crate::mainss::is_activity(pkg, &meta.mission_group) {
        if !crate::mainss::entered(state)
            || state.get_i64(&["mission", "missionGroups", &meta.mission_group]) == Some(1)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        // 关卡存档没有通关时间，兑换期只能领取活动期已经记录的进度。
        if crate::mainss::playing(pkg, &meta.mission_group, now) {
            out.changed |= mainss::update_mission(state, pkg, meta, now)?;
        }
    }
    let mission_id = meta.id.as_str();
    let is_mission_only = meta.mission_group == mission_only::ID;
    if is_mission_only
        && (!mission_only::reward_open(pkg, now) || !mission_only::objective_complete(state, meta))
    {
        return Ok(());
    }
    let is_act54side = meta.mission_group == crate::act54side::ID;
    if is_act54side {
        if !crate::act54side::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act54side::refresh_mission(state, pkg, meta)?;
    }
    let is_act32side = meta.mission_group == crate::act32side::ID;
    if is_act32side {
        if !crate::act32side::unlocked(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act32side::update_mission(state, pkg, meta, None)?;
    }
    if meta.mission_group == crate::act36side::ID {
        if !crate::act36side::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act36side::update_mission(state, pkg, meta, None)?;
    }
    let is_act24side = act24side::is_edition(&meta.mission_group);
    let is_act27side = crate::act27side::is_activity(&meta.mission_group);
    if meta.mission_group == crate::act45side::ID {
        if !crate::act45side::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act45side::update(state, pkg, meta)?;
    }
    if is_act24side {
        if !crate::act24side::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act24side::update_mission(state, pkg, meta, None)?;
    }
    if is_act27side {
        if !crate::act27side::event::entered(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act27side::update(state, pkg, meta, None)?;
    }
    if crate::act13d5::is_edition(&meta.mission_group)
        && activity_reward_window_open(state, pkg, now, meta, group)
    {
        out.changed |= update_act13d5_mission(state, pkg, meta, None)?;
    }
    let is_act19side = act19side::is_edition(&meta.mission_group);
    if is_act19side {
        if !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(());
        }
        out.changed |= act19side::update_mission(state, pkg, meta, None)?;
    }
    let is_act53side = meta.mission_group == crate::arkodc::ACTIVITY_ID;
    if is_act53side {
        if !act53side::claim_open(state, pkg, now)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        let Some(changed) = act53side::refresh_mission(state, pkg, meta)? else {
            return Ok(());
        };
        out.changed |= changed;
    }
    let is_act29side = act29side::is_edition(&meta.mission_group);
    if is_act29side {
        out.changed |= act29side::refresh_claim(state, pkg, now, meta, group)?;
    }
    if v2 && matches!(meta.mission_group.as_str(), crate::act11d0::ORIGINAL | crate::act11d0::RERUN) {
        return act11d0::claim(state, pkg, now, meta, group, out);
    }
    if act20side::is_edition(&meta.mission_group) {
        out.changed |= act20side::refresh_claim(state, pkg, now, meta, group)?;
    }
    let siracusano = matches!(meta.mission_group.as_str(), crate::act21side::ORIGINAL | crate::act21side::RERUN);
    let lone_trail = act25side::is_edition(&meta.mission_group);
    let firework = matches!(
        meta.mission_group.as_str(),
        crate::act38side::ORIGINAL | crate::act38side::RERUN
    );
    if firework {
        if !act38side::claim_open(state, pkg, now, &meta.mission_group)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act38side::refresh_mission(state, pkg, meta)?;
    }
    let gunsmith = matches!(
        meta.mission_group.as_str(),
        crate::act42side::content::ORIGINAL | crate::act42side::content::RERUN
    );
    if gunsmith {
        if !act42side::claim_open(state, pkg, now, &meta.mission_group)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act42side::refresh_mission(state, pkg, meta)?;
    }
    let informant = act44side::is_edition(&meta.mission_group);
    if informant {
        if !act44side::entry_unlocked(state)
            || !activity_reward_window_open(state, pkg, now, meta, group)
        {
            return Ok(());
        }
        out.changed |= act44side::refresh_mission(state, pkg, meta)?;
    }
    let rebuild = matches!(
        meta.mission_group.as_str(),
        crate::act46side::ORIGINAL | crate::act46side::RERUN
    );
    if rebuild {
        if !act46side::claim_open(state, pkg, now, &meta.mission_group) {
            return Ok(());
        }
        out.changed |= act46side::refresh_mission(state, pkg, meta)?;
    }
    if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
        || !activity_reward_window_open(state, pkg, now, meta, group)
        || ((siracusano || is_act29side) && stage_state(state, "main_01-10") < 2)
        || (lone_trail && !crate::act25side::content::stage_clear(state, crate::act25side::content::ENTRY_STAGE))
    {
        return Ok(());
    }
    let rewards = if generic_act9d0 {
        std::borrow::Cow::Owned(act9d0::claim_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::default_activity::ID {
        std::borrow::Cow::Owned(default_activity::rewards(meta))
    } else if siracusano {
        std::borrow::Cow::Owned(act21side::claim_rewards(state, pkg, meta)?)
    } else if is_act19side {
        std::borrow::Cow::Owned(act19side::claim_rewards(state, pkg, meta)?)
    } else if lone_trail {
        std::borrow::Cow::Owned(act25side::claim_rewards(state, pkg, meta)?)
    } else if is_act29side {
        std::borrow::Cow::Owned(act29side::claim_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::act38side::RERUN {
        std::borrow::Cow::Owned(act38side::rerun_rewards(state, pkg, meta)?)
    } else if gunsmith {
        std::borrow::Cow::Owned(act42side::claim_rewards(state, pkg, meta)?)
    } else if is_mission_only {
        std::borrow::Cow::Owned(mission_only::task_rewards(pkg, meta)?)
    } else if meta.mission_group == act44side::RERUN {
        std::borrow::Cow::Owned(act44side::rerun_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::act46side::RERUN {
        std::borrow::Cow::Owned(act46side::rerun_rewards(state, pkg, meta)?)
    } else if meta.mission_group == crate::act13d5::RERUN {
        std::borrow::Cow::Owned(meta.rewards.iter().cloned()
            .flat_map(|reward| crate::template_shop::casimir_rerun_rewards(pkg, state, reward))
            .collect())
    } else if matches!(meta.mission_group.as_str(), crate::act20side::RERUN | crate::act27side::RERUN) {
        let mut grants = Vec::new();
        for reward in &meta.rewards {
            if reward.item_type == "FURN" {
                grants.extend(crate::grant::replicate_furniture(state, pkg, &meta.mission_group, reward)?);
            } else {
                grants.push(reward.clone());
            }
        }
        std::borrow::Cow::Owned(grants)
    } else {
        std::borrow::Cow::Borrowed(meta.rewards.as_slice())
    };
    state.set_i64(
        &[
            "mission",
            "missions",
            ACTIVITY_MISSION_TYPE,
            mission_id,
            "state",
        ],
        MISSION_STATE_CLAIMED,
    )?;
    out.changed = true;
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty, v2 || is_act53side)?;
    if meta.mission_group == crate::act45side::ID
        && rewards.iter().any(|reward| reward.item_type == "CHAR")
    {
        crate::medal_progress::settle_act45side_character_medal(state, pkg, now)?;
    }
    if meta.mission_group == crate::act24side::COLLAB_SEQUEL
        && rewards.iter().any(|reward| reward.item_type == "CHAR")
    {
        crate::medal_progress::refresh_medals(state, pkg, now)?;
    }
    if is_act54side && rewards.iter().any(|reward| reward.item_type == "CHAR") {
        crate::medal_progress::settle_ungrouped_activity_medals(state, pkg, now, crate::act54side::ID)?;
    }
    if is_multiplay_verify2 {
        crate::medal_progress::settle_ungrouped_activity_medals(
            state, pkg, now, crate::multiplay_verify2::ID,
        )?;
    }
    if is_act32side
        && rewards
            .iter()
            .any(|reward| reward.id == "char_4126_fuze" && reward.item_type == "CHAR")
    {
        crate::medal_progress::settle_act32side_recruitment_medal(state, pkg, now)?;
    }
    if is_act24side {
        refresh_act24side_missions(state, pkg, &meta.mission_group, now)?;
    }
    if is_act27side {
        crate::medal_progress::settle_volcano_medals(state, pkg, now)?;
    }
    if crate::act13d5::is_edition(&meta.mission_group) {
        crate::medal_progress::settle_casimir_progress_medals(state, pkg, now)?;
    }
    sync_arkhub_mission_coin(state, &rewards)?;
    complete_rewardless_activity_group(state, &meta.mission_group, group)?;
    if is_act53side
        && (rewards.iter().any(|reward| reward.item_type == "CHAR")
            || state.get_i64(&["mission", "missionGroups", &meta.mission_group]) == Some(1))
    {
        let medal_group = pkg
            .record(ACTIVITY_TABLE, "BasicInfo", &meta.mission_group)
            .and_then(|activity| activity.str("MedalGroupId"));
        crate::medal_progress::settle_activity_medal_group(state, pkg, now, medal_group)?;
    }
    if siracusano {
        crate::medal_progress::settle_siracusano_medals(state, pkg, now)?;
    }
    if is_act19side {
        crate::medal_progress::settle_act19side_medals(state, pkg, now)?;
    }
    if lone_trail {
        crate::medal_progress::settle_lone_trail_medals(state, pkg, now)?;
    }
    if is_act29side {
        crate::medal_progress::settle_tuning_medals(state, pkg, now)?;
    }
    if firework {
        crate::medal_progress::settle_firework_medals(state, pkg, now)?;
    }
    if gunsmith {
        crate::medal_progress::settle_gunsmith_medals(state, pkg, now)?;
    }
    if informant {
        crate::medal_progress::settle_act44side_mission_medals(state, pkg, now)?;
    }
    if rebuild {
        crate::medal_progress::settle_act46side_mission_medals(state, pkg, now)?;
    }
    Ok(())
}

// —— 领取 ——

fn confirm_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    confirm_one_version(state, pkg, now, mission_id, out, false, true)
}

fn confirm_one_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
    v2: bool,
    exchange_period_rewards: bool,
) -> Result<(), RuleError> {
    if mission_id.starts_with("newguide_") {
        return guide_v3::confirm(state, pkg, now, mission_id, out);
    }
    if mission_id.starts_with("1vautochessActivity_") {
        let granted = crate::autochess_verify1::progression::confirm_missions(
            state, pkg, now, ActivityClaim::Single(mission_id),
        )?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed |= granted.changed;
        return Ok(());
    }
    let Some(meta) = load_mission(pkg, mission_id) else {
        return confirm_data_only_mission(state, pkg, now, mission_id, out, v2);
    };
    if let Some(activity_id) = mainss::permanent_activity(pkg, &meta) {
        if !mainss::prepare_permanent_claim(state, pkg, &meta, activity_id, now, out)? {
            return Ok(());
        }
    }
    if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
        || !is_unlocked(state, pkg, mission_id)
    {
        return Ok(());
    }
    // 周期切换后，旧组残留节点不能再给当前周期兑换点数或经验。
    if meta.ty == "DAILY" && meta.mission_group != daily_mission_group(pkg, now) {
        return Ok(());
    }
    if meta.ty == SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE
        && (!active_special_operator_weekly_ids(pkg, now)
            .iter()
            .any(|id| id == mission_id)
            || !special_operator_board_unlocked(state, pkg)
            || owned_special_operators(state, pkg).is_empty())
    {
        return Ok(());
    }
    if !progress_full(state, &meta) {
        return Ok(());
    }
    if meta.ty == SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE {
        let Some(char_id) = crate::special_operator::pinned_recipient(state, pkg) else { return Ok(()) };
        if !crate::special_operator::can_gain_exp(state, pkg, &char_id) {
            return Ok(());
        }
        let amount = meta.rewards.iter().filter(|reward| reward.item_type == "SO_CHAR_EXP")
            .fold(0i64, |sum, reward| sum.saturating_add(reward.count));
        if amount <= 0 { return Ok(()) }
        crate::special_operator::gain_exp(state, pkg, now, &char_id, amount)?;
        for reward in meta.rewards.iter().filter(|reward| reward.item_type == "SO_CHAR_EXP") {
            merge_items(&mut out.items, vec![GrantedItem {
                id: reward.id.clone(), count: reward.count, ty: reward.item_type.clone(),
            }]);
            out.reward_items.push(json!({"id":reward.id,"count":reward.count,"type":reward.item_type}));
        }
        let target = target_of(&meta);
        write_node(state, &meta, MISSION_STATE_CLAIMED, target, target)?;
        out.changed = true;
        return Ok(());
    }
    let progress = progress_of(state, &meta);
    let (target, value) = progress.first().copied().unwrap_or((1, 1));
    let target = target.max(1);
    // GainTeamChar：官方 target 恒 1，真实门槛是 Param[1]（guide_48 = 3 个势力），
    // 组内 value 不到门槛时不可领取（否则 1 个势力就能领走 guide_48）。
    if meta.template == "GainTeamChar" {
        let cap = int_or(param_at(&meta, 1), 1).max(1);
        if value < cap {
            return Ok(());
        }
    }
    // 官方进度只增不减：真实档已领取条目存在 value > target 的超额样本（sub_11 = 2/1、
    // guide_34 = 12/1），领取时不得把 value 拉回 target。
    write_node(
        state,
        &meta,
        MISSION_STATE_CLAIMED,
        target,
        value.max(target),
    )?;
    out.changed = true;
    let mut rewards: Vec<RewardBundle> = Vec::new();
    match meta.ty.as_str() {
        "DAILY" | "WEEKLY" => {
            let is_weekly = meta.ty == "WEEKLY";
            let (point_field, type_key, group) = if is_weekly {
                ("weeklyPoint", "WEEKLY", weekly_reward_group(pkg, now))
            } else {
                ("dailyPoint", "DAILY", daily_reward_group(pkg, now))
            };
            let mut points = state
                .get_i64(&["mission", "missionRewards", point_field])
                .unwrap_or(0)
                .saturating_add(meta.periodical_point);
            state.set_i64(&["mission", "missionRewards", point_field], points)?;
            // 逐层达成：按表里「当前组」的 SortIndex 顺序消耗点数，点数不足即停止。
            // 不能只遍历存档里已有的键：新周期第一次领奖时存档还没有当前组的档位。
            // 原生单领响应不携带物品；保留档位供其独立的兑换入口展示。
            // 批量确认有 items 回执，可在同一次事务中兑换。
            let tiers = if exchange_period_rewards && !group.is_empty() {
                period_rewards_for_group(pkg, is_weekly, &group, now)
            } else {
                Vec::new()
            };
            for (_, reward_def) in tiers {
                let already = state
                    .get_i64(&[
                        "mission",
                        "missionRewards",
                        "rewards",
                        type_key,
                        reward_def.id.as_str(),
                    ])
                    .unwrap_or(0);
                if already != 0 {
                    continue;
                }
                if points < reward_def.cost {
                    break;
                }
                points -= reward_def.cost;
                state.set_i64(&["mission", "missionRewards", point_field], points)?;
                state.set_i64(
                    &[
                        "mission",
                        "missionRewards",
                        "rewards",
                        type_key,
                        reward_def.id.as_str(),
                    ],
                    1,
                )?;
                rewards.extend(reward_def.rewards);
            }
        }
        _ => rewards.extend(meta.rewards),
    }
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty, v2)?;
    complete_rewardless_group(state, pkg, &meta.mission_group)?;
    // 同链下一个任务置为进行中并立即回算一次（目标位按内容包口径；保留存档里已有的目标值）。
    if let Some(next) = next_mission_id(state, pkg, mission_id) {
        if let Some(next_meta) = meta_of(pkg, &next) {
            let target = progress_of(state, &next_meta)
                .first()
                .map(|(target, _)| *target)
                .unwrap_or_else(|| target_of(&next_meta))
                .max(1);
            let value = progress_of(state, &next_meta)
                .first()
                .map(|(_, value)| *value)
                .unwrap_or(0);
            if write_node(state, &next_meta, MISSION_STATE_ACTIVE, target, value)? {
                refresh_mission(state, pkg, &next_meta)?;
            }
        }
    }
    if meta.ty == "SUB" && !meta.mission_group.is_empty() {
        ensure_group(state, pkg, &meta.mission_group)?;
    }
    unlock_ready_missions(state, pkg)?;
    if meta.have_sub_mission_to_unlock || matches!(meta.ty.as_str(), "MAIN" | "SUB") {
        sync_sub_missions(state, pkg)?;
    }
    Ok(())
}

/// /mission/confirmMission。
pub fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one(state, pkg, now, mission_id, &mut out)?;
    Ok(out)
}

/// 当前单条领取：消耗品使用经核验期限的数字实例；由分片准备态提交。
pub fn confirm_mission_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one_version(state, pkg, now, mission_id, &mut out, true, true)?;
    Ok(out)
}

/// 单领周期任务只增加点数；实际档位奖励由 exchangeMissionRewards 兑换。
pub fn confirm_single_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one_version(state, pkg, now, mission_id, &mut out, true, false)?;
    Ok(out)
}

/// /mission/confirmMissionList（逐条领取并聚合奖励）。
///
/// 单条失败不中断整批：参考实现 `collectConfirmedMissionItems` 对每条 try/catch
/// （未达成/已领取都静默跳过），批量端点的语义是「能领多少领多少」，
/// 不能因为某一条触发规则错误就整批失败、让其余已完成任务领不到奖励。
pub fn confirm_mission_list(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: skip failed mission");
        }
    }
    Ok(out)
}

/// 当前批量领取：单条规则错误回滚该条状态及奖励，其余条目仍可领取。
/// 旧入口保留给未标记版本的 WAL，避免改变历史失败条目的重放结果。
pub fn confirm_mission_list_atomic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        let mut prepared = state.fork();
        let mut item_out = MissionOutcome::default();
        match confirm_one_version(&mut prepared, pkg, now, mission_id, &mut item_out, true, true) {
            Ok(()) => {
                if item_out.changed {
                    *state = prepared;
                }
                out.changed |= item_out.changed;
                merge_items(&mut out.items, item_out.items);
                out.reward_items.extend(item_out.reward_items);
            }
            Err(err) => {
                tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: discard failed mission");
            }
        }
    }
    Ok(out)
}

/// /mission/autoConfirmMissions（按类型遍历存档任务）。
pub fn auto_confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
) -> Result<MissionOutcome, RuleError> {
    auto_confirm_missions_version(state, pkg, now, mission_type, false)
}

/// 当前自动领取，任务奖励走版本化消耗品发放路径。
pub fn auto_confirm_missions_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
) -> Result<MissionOutcome, RuleError> {
    auto_confirm_missions_version(state, pkg, now, mission_type, true)
}

fn auto_confirm_missions_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if mission_type.is_empty() {
        return Ok(out);
    }
    if mission_type == guide_v3::BUCKET {
        guide_v3::refresh(state, pkg, now)?;
    }
    let mut ids = state
        .object_keys(&["mission", "missions", mission_type])
        .unwrap_or_default();
    if mission_type == guide_v3::BUCKET {
        ids.sort_unstable();
    }
    for mission_id in ids {
        confirm_one_version(state, pkg, now, &mission_id, &mut out, v2, true)?;
    }
    Ok(out)
}

/// /mission/confirmMissionGroup。
pub fn confirm_mission_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MissionOutcome, RuleError> {
    confirm_mission_group_version(state, pkg, now, group_id, false)
}

/// 当前任务组领取；历史入口保留旧消耗品解释。
pub fn confirm_mission_group_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MissionOutcome, RuleError> {
    confirm_mission_group_version(state, pkg, now, group_id, true)
}

fn confirm_mission_group_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    if group_id == mission_only::ID {
        return mission_only::confirm_group(state, pkg, now, v2);
    }
    let mut out = MissionOutcome::default();
    if state
        .get_i64(&["mission", "missionGroups", group_id])
        .unwrap_or(0)
        != 0
    {
        return Ok(out);
    }
    let Some(group) = load_group(pkg, group_id) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group)
        || (group.start_ts > 0 && now < group.start_ts)
        || (group.end_ts > 0 && now > group.end_ts)
        || group.mission_ids.is_empty()
    {
        return Ok(out);
    }
    for mission_id in &group.mission_ids {
        let Some(meta) = meta_of(pkg, mission_id) else {
            return Ok(out);
        };
        if state_of(state, &meta.ty, mission_id) != MISSION_STATE_CLAIMED {
            return Ok(out);
        }
    }
    grant_mission_rewards(state, pkg, now, &group.rewards, &mut out, &group.ty, v2)?;
    out.group_rewards = out.reward_items.clone();
    state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    seed_following_guide_groups(state, pkg, group_id)?;
    sync_sub_missions(state, pkg)?;
    unlock_ready_missions(state, pkg)?;
    out.changed = true;
    Ok(out)
}

/// /mission/confirmMultiGroupMissionList（先逐条确认任务、再逐组领取）。
///
/// 官服抓包（参考实现 mission-batch.ts 记录 R-1786877191677-0085）显示客户端此端点
/// 实际传 `missionIds`；旧实现只读 `missionGroupIds` 并按任务组处理，导致批量领取空转。
/// 语义对齐参考实现 `collectMultiGroupMissionItems`：
/// - `mission_ids` 先逐条 confirm（单条失败不中断）；
/// - `group_ids` 是兼容输入，逐组 confirm、奖励入账但不并入该批量响应的 items；
///   单组端点自己的响应使用 MissionGroupRewards（包含 charGet），与此批量契约不同；
/// - 响应 items 只含任务奖励（与参考实现一致）。
pub fn confirm_multi_group_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMultiGroupMissionList: skip failed mission");
        }
    }
    for group_id in group_ids {
        match confirm_mission_group(state, pkg, now, group_id) {
            Ok(group_outcome) => out.changed |= group_outcome.changed,
            Err(err) => {
                tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: skip failed group");
            }
        }
    }
    Ok(out)
}

/// 当前多组批量领取：任务及兼容组输入都按单项准备，成功后才发布状态。
/// 兼容组奖励复用实际发货生成的 RewardItemModel，不重复发放或重建 charGet。
pub fn confirm_multi_group_missions_atomic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = confirm_mission_list_atomic(state, pkg, now, mission_ids)?;
    for group_id in group_ids {
        let mut prepared = state.fork();
        match confirm_mission_group_v2(&mut prepared, pkg, now, group_id) {
            Ok(group_outcome) => {
                if group_outcome.changed {
                    *state = prepared;
                }
                out.changed |= group_outcome.changed;
                merge_items(&mut out.items, group_outcome.items);
                out.reward_items.extend(group_outcome.reward_items);
            }
            Err(err) => {
                tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: discard failed group");
            }
        }
    }
    Ok(out)
}

/// /mission/exchangeMissionRewards。
pub fn exchange_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
) -> Result<MissionOutcome, RuleError> {
    exchange_mission_rewards_version(state, pkg, now, reward_id, false)
}

/// 当前周期奖励兑换；旧入口仅供历史 WAL。
pub fn exchange_mission_rewards_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
) -> Result<MissionOutcome, RuleError> {
    exchange_mission_rewards_version(state, pkg, now, reward_id, true)
}

fn exchange_mission_rewards_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some(mut reward_def) = load_period_reward(pkg, reward_id) else {
        return Ok(out);
    };
    let (point_field, type_key) = if reward_def.is_weekly {
        ("weeklyPoint", "WEEKLY")
    } else {
        ("dailyPoint", "DAILY")
    };
    // 只允许兑换当期奖励组的档位：跨期后旧档位 id 已从存档档位表移除，若不校验，
    // 客户端报一个历史 rewardId 就能用当期点数换到上一期（甚至过期活动）的奖励。
    let current_group = if reward_def.is_weekly {
        weekly_reward_group(pkg, now)
    } else {
        daily_reward_group(pkg, now)
    };
    if current_group.is_empty() || reward_def.group_id != current_group {
        return Ok(out);
    }
    if !reward_def.is_weekly && collection::historical_daily_point(pkg, now).is_some() {
        if let Some((_, current)) = period_rewards_for_group(pkg, false, &current_group, now)
            .into_iter().find(|(_, def)| def.id == reward_id)
        {
            reward_def.rewards = current.rewards;
        }
    }
    if state
        .get_i64(&["mission", "missionRewards", "rewards", type_key, reward_id])
        .unwrap_or(0)
        != 0
    {
        // 已领取：把奖励内容原样回显（客户端据此停止重试，不重复发货）。
        let granted = reward_def
            .rewards
            .iter()
            .map(|bundle| GrantedItem {
                id: bundle.id.clone(),
                count: bundle.count,
                ty: bundle.item_type.clone(),
            })
            .collect::<Vec<_>>();
        merge_items(&mut out.items, granted);
        return Ok(out);
    }
    let points = state
        .get_i64(&["mission", "missionRewards", point_field])
        .unwrap_or(0);
    if points < reward_def.cost {
        return Ok(out);
    }
    state.set_i64(
        &["mission", "missionRewards", point_field],
        points - reward_def.cost,
    )?;
    state.set_i64(
        &["mission", "missionRewards", "rewards", type_key, reward_id],
        1,
    )?;
    grant_mission_rewards(state, pkg, now, &reward_def.rewards, &mut out, type_key, v2)?;
    out.changed = true;
    Ok(out)
}
