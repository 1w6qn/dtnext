//! 按时间推进版本启用基建规则；同一批的启用条件在修改状态前统一读取。

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;


use Phase::{AfterAdvance, BeforeAdvance};
use Projection::{KeepScales, RefreshAtSameTime, RefreshScales};

/// 最早的带版本时间推进同时启用会客室保底。
const BUILDING_ELAPSED_CLUE_GUARANTEE: u8 = 1;
/// 版本 2 增加制造站仓库容量限制。
const BUILDING_ELAPSED_WAREHOUSE: u8 = 2;
/// 版本 3 在开始计时时锁定订单种类和基础时长。
const BUILDING_ELAPSED_FIXED_ORDERS: u8 = 3;
/// 版本 4 启用宿舍单体回复的目标锁定。
const BUILDING_ELAPSED_DORM_LOCK: u8 = 4;
/// 版本 5 为建成的空白贸易站启动首单。
const BUILDING_ELAPSED_TRADE_INIT: u8 = 5;
/// 版本 6 用实际训练时间计算下一次专精的减时。
const BUILDING_ELAPSED_TRAIN_ASSIST: u8 = 6;
/// 版本 7 在全程协助结束时按教官归属武道积分。
const BUILDING_ELAPSED_TRAIN_WISDOM: u8 = 7;
/// 版本 8 扩展「公事公办」覆盖的中枢回复技能。
const BUILDING_ELAPSED_CONTROL_EXPANSION: u8 = 8;
/// 版本 9 分开计算「坚毅随和」的全员与同派系回复。
const BUILDING_ELAPSED_CONTROL_FACTION_MOOD: u8 = 9;
/// 版本 10 会客室空岗消费时间但不增加搜集进度。
const BUILDING_ELAPSED_CLUE_IDLE: u8 = 10;
/// 版本 11 在办公室联络次数满库时暂停心情消耗。
const BUILDING_ELAPSED_HIRE_IDLE_MOOD: u8 = 11;
/// 版本 12 只给符合派系人数门槛的贸易站应用对应中枢加成。
const BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD: u8 = 12;
/// 版本 13 按所在宿舍计算带有本房限定的资源点产出。
const BUILDING_ELAPSED_LOCAL_DORM_POINTS: u8 = 13;
/// 版本 14 在定时线索完成时结算技能倾向。
const BUILDING_ELAPSED_CLUE_TENDENCY: u8 = 14;
/// 版本 15 对齐回收站倒计时与产出结算的秒边界。
const BUILDING_ELAPSED_RECYCLE_COMPLETION: u8 = 15;
/// 版本 16 修正宿舍自身、排除自身与具名联动恢复的技能作用域。
const BUILDING_ELAPSED_DORM_SKILL_SCOPES: u8 = 16;
/// 版本 17 使用结算后的实际心情，包括浮点值。
const BUILDING_ELAPSED_PRECISE_AP: u8 = 17;
/// 版本 18 按请求时刻的心情排行自动换班预设。
const BUILDING_ELAPSED_TIMED_AUTO_PRESET: u8 = 18;
/// 版本 19 按宿舍进驻顺序触发「患难之交」。
const BUILDING_ELAPSED_DORM_ENTRY_ORDER: u8 = 19;
/// 版本 20 接入加工站按配方适用的固定心情成本修正。
const BUILDING_ELAPSED_WORKSHOP_AP_COST: u8 = 20;
/// 版本 21 将车尔尼的宿舍恢复限制为一名未满心情的同宿舍干员。
const BUILDING_ELAPSED_DORM_MEASURE_SCOPE: u8 = 21;
/// 版本 22 按当前锁定订单应用贸易长单技能的个人心情减耗。
const BUILDING_ELAPSED_TRADE_LONG_MOOD: u8 = 22;
/// 版本 23 按同站派系成员是否存在应用额外订单效率。
const BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE: u8 = 23;
/// 版本 24 按贸易站古米在岗条件应用制造站作战记录生产力。
const BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE: u8 = 24;
/// 版本 25 按宿舍其他干员数量应用 `dorm_rec_oneself2` 自身恢复。
const BUILDING_ELAPSED_DORM_SELF_COUNT: u8 = 25;
/// 版本 26 将加工站宿舍心情阈值从严格小于修正为含等于。
const BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD: u8 = 26;
/// 版本 27 将回收站个人心情减耗投影到 `buff.apCost.self`。
const BUILDING_ELAPSED_RECYCLE_MOOD_COST: u8 = 27;
/// 版本 28 将赤金产线提供技能跨贸易站共享，但不回馈提供者所在站。
const BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL: u8 = 28;
/// 版本 29 叠加解析一个生产技能描述中的多段资源点效率条件。
const BUILDING_ELAPSED_MULTI_RESOURCE_SPEED: u8 = 29;
/// 版本 30 使 `manu_prod_spd&trade` 仅影响赤金制造配方。
const BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE: u8 = 30;
/// 版本 31 按内容包配方类型筛选 `manu_formula_spd` 生产力。
const BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE: u8 = 31;
/// 版本 32 修正“消除自身心情消耗影响”仅抑制干员自耗技能，不清除房间基础消耗。
const BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE: u8 = 32;
/// 版本 33 修正 `manu_constrLv` 的设施等级和排除活动室。
const BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE: u8 = 33;
/// 版本 34 仅在训练室存在进行中的技能专精时应用 `control_train_spd`。
const BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE: u8 = 34;
/// 版本 35 实现 `meet_team&char`，并只放大实际生效的会客室派系倾向。
const BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE: u8 = 35;
/// 版本 36 由内容包贸易站相位选择新普通订单的权重档位。
const BUILDING_ELAPSED_TRADE_ORDER_RARITY: u8 = 36;
/// 版本 37 按技能描述排除活动室人员，修正基建计数型技能范围。
const BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION: u8 = 37;
/// 版本 38 使固定两件交付订单按实际交付数选择周期。
const BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE: u8 = 38;
/// 版本 39 初始化直达基建/干员操作中的新控制中枢技能投影。
pub const BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE: u8 = 39;
/// 版本 40 在 04:00/16:00 生成 normal/assist/private 信赖气泡，替代逐秒累积。
const BUILDING_ELAPSED_FAVOR_BUBBLES: u8 = 40;
/// 41：加工站按配方显示铁匠及晶体技能，不重新解释旧 WAL。
const BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE: u8 = 41;
/// 中枢派系效果按技能数据中的名单结算，既有日志保留旧档案字段判定。
pub const BUILDING_ELAPSED_CONTROL_FACTION_ROSTER: u8 = 42;
/// Correctly decode training and workshop skills and restore missing manufacturing capacities.
pub const BUILDING_ELAPSED_SKILL_DATA_FIXES: u8 = 43;
/// 在建制造站使用已完工相位的基础仓容。
const BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE: u8 = 44;

/// 版本 45 保留涣散的办公室干员提供的无加成联络工作。
const BUILDING_ELAPSED_HIRE_TIRED_WORK: u8 = 45;

/// 版本 46 将无人进驻的制造站置为暂停，不重算 v45 的历史区间。
const BUILDING_ELAPSED_MANUFACTURE_STAFFING: u8 = 46;

/// 版本 47：贸易站随进驻启停，制造与贸易在生产停止时暂停心情消耗。
const BUILDING_ELAPSED_PRODUCTION_IDLE: u8 = 47;

pub const CURRENT_VERSION: u8 = BUILDING_ELAPSED_PRODUCTION_IDLE;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    BeforeAdvance,
    AfterAdvance,
}

#[derive(Clone, Copy)]
enum Projection {
    KeepScales,
    RefreshScales,
    RefreshAtSameTime,
}

struct Milestone {
    version: u8,
    phase: Phase,
    projection: Projection,
    enabled: fn(&mut PlayerState) -> bool,
    activate: fn(&mut PlayerState, &Package, i64) -> Result<()>,
}

fn manufacture_partner_presence_enabled(player: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(player, &["building", "manufacturePartnerPresence"]).is_some()
}

// 普通开关只读自身标记，再调用规则层按时间启用。
macro_rules! step {
    ($version:expr, $phase:ident, $projection:ident, $enabled:path => $activate:path) => {
        Milestone {
            version: $version,
            phase: $phase,
            projection: $projection,
            enabled: |player| $enabled(player),
            activate: |player, _, ts| {
                $activate(player, ts)?;
                Ok(())
            },
        }
    };
}

// 顺序是重放语义的一部分，不按版本号排序。线索作用域的最低版本晚于线索倾向，
// 因而走到作用域启用时，倾向已经启用或会在本轮更早启用。
const MILESTONES: &[Milestone; 48] = &[
    step!(0, BeforeAdvance, RefreshAtSameTime, crate::recycle::enabled => crate::recycle::enable),
    step!(BUILDING_ELAPSED_CLUE_GUARANTEE, BeforeAdvance, KeepScales, crate::clue::guarantee_enabled => crate::clue::enable_guarantee),
    step!(BUILDING_ELAPSED_FAVOR_BUBBLES, BeforeAdvance, KeepScales, crate::intimacy::favor_bubbles_enabled => crate::intimacy::enable_favor_bubbles),
    step!(BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION, AfterAdvance, RefreshScales, crate::building_skills::activity_room_exclusion_enabled => crate::building_skills::enable_activity_room_exclusion),
    step!(BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE, AfterAdvance, RefreshScales, crate::trading::order_duration_scope_enabled => crate::trading::enable_order_duration_scope),
    step!(BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE, AfterAdvance, RefreshScales, crate::mood::control_static_skill_scope_enabled => crate::mood::enable_control_static_skill_scope),
    step!(BUILDING_ELAPSED_WAREHOUSE, AfterAdvance, KeepScales, crate::manufacture::warehouse_enabled => crate::manufacture::enable_warehouse),
    Milestone {
        version: BUILDING_ELAPSED_FIXED_ORDERS,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: |player| crate::trading::fixed_orders_enabled(player),
        activate: |player, package, ts| {
            crate::trading::enable_fixed_orders(player, ts)?;
            crate::trading::prepare_fixed_orders(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_DORM_LOCK, AfterAdvance, RefreshScales, crate::mood::dorm_lock_enabled => crate::mood::enable_dorm_lock),
    step!(BUILDING_ELAPSED_TRADE_INIT, AfterAdvance, RefreshScales, crate::trading::trade_init_enabled => crate::trading::enable_trade_init),
    step!(BUILDING_ELAPSED_TRAIN_ASSIST, AfterAdvance, RefreshScales, crate::specialization::training_assist_enabled => crate::specialization::enable_training_assist),
    Milestone {
        version: BUILDING_ELAPSED_TRAIN_WISDOM,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: |player| crate::specialization::training_wisdom_enabled(player),
        activate: |player, package, ts| {
            crate::specialization::enable_training_wisdom(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_CONTROL_EXPANSION, AfterAdvance, RefreshScales, crate::mood::control_expansion_enabled => crate::mood::enable_control_expansion),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_MOOD, AfterAdvance, RefreshScales, crate::mood::control_faction_mood_enabled => crate::mood::enable_control_faction_mood),
    step!(BUILDING_ELAPSED_CLUE_IDLE, AfterAdvance, KeepScales, crate::clue::elapsed_idle_enabled => crate::clue::enable_elapsed_idle),
    step!(BUILDING_ELAPSED_HIRE_IDLE_MOOD, AfterAdvance, RefreshScales, crate::accrue::hire_idle_mood_enabled => crate::accrue::enable_hire_idle_mood),
    step!(BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD, AfterAdvance, RefreshScales, crate::mood::control_trade_threshold_enabled => crate::mood::enable_control_trade_threshold),
    step!(BUILDING_ELAPSED_LOCAL_DORM_POINTS, AfterAdvance, RefreshScales, crate::resource_points::local_dorm_points_enabled => crate::resource_points::enable_local_dorm_points),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY, AfterAdvance, RefreshScales, crate::clue::tendency_enabled => crate::clue::enable_tendency),
    step!(BUILDING_ELAPSED_RECYCLE_COMPLETION, AfterAdvance, RefreshScales, crate::recycle::completion_fix_enabled => crate::recycle::enable_completion_fix),
    step!(BUILDING_ELAPSED_DORM_SKILL_SCOPES, AfterAdvance, RefreshScales, crate::mood::dorm_skill_scope_fix_enabled => crate::mood::enable_dorm_skill_scope_fix),
    step!(BUILDING_ELAPSED_PRECISE_AP, AfterAdvance, RefreshScales, crate::mood::building_ap_fix_enabled => crate::mood::enable_building_ap_fix),
    step!(BUILDING_ELAPSED_TIMED_AUTO_PRESET, AfterAdvance, KeepScales, crate::room::timed_auto_preset_enabled => crate::room::enable_timed_auto_preset),
    step!(BUILDING_ELAPSED_DORM_ENTRY_ORDER, AfterAdvance, KeepScales, crate::room::dorm_entry_order_enabled => crate::room::enable_dorm_entry_order),
    step!(BUILDING_ELAPSED_WORKSHOP_AP_COST, AfterAdvance, RefreshScales, crate::workshop_synth::fixed_workshop_ap_cost_enabled => crate::workshop_synth::enable_fixed_workshop_ap_cost),
    step!(BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE, AfterAdvance, RefreshScales, crate::workshop::formula_wire_enabled => crate::workshop::enable_formula_wire),
    step!(BUILDING_ELAPSED_DORM_MEASURE_SCOPE, AfterAdvance, RefreshScales, crate::mood::dorm_measure_scope_enabled => crate::mood::enable_dorm_measure_scope),
    step!(BUILDING_ELAPSED_TRADE_LONG_MOOD, AfterAdvance, RefreshScales, crate::trading::long_order_mood_enabled => crate::trading::enable_long_order_mood),
    step!(BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, crate::room_speed::trade_partner_presence_enabled => crate::room_speed::enable_trade_partner_presence),
    Milestone {
        version: BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: manufacture_partner_presence_enabled,
        activate: |player, _, ts| {
            crate::ext::ext_set_i64(
                player,
                &["building", "manufacturePartnerPresence"],
                ts,
            )?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_DORM_SELF_COUNT, AfterAdvance, RefreshScales, crate::mood::dorm_self_count_fix_enabled => crate::mood::enable_dorm_self_count_fix),
    step!(BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD, AfterAdvance, KeepScales, crate::workshop_synth::workshop_dorm_threshold_fix_enabled => crate::workshop_synth::enable_workshop_dorm_threshold_fix),
    step!(BUILDING_ELAPSED_RECYCLE_MOOD_COST, AfterAdvance, RefreshScales, crate::recycle::mood_cost_projection_enabled => crate::recycle::enable_mood_cost_projection),
    step!(BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL, AfterAdvance, RefreshScales, crate::room_speed::trade_gold_line_global_enabled => crate::room_speed::enable_trade_gold_line_global),
    step!(BUILDING_ELAPSED_MULTI_RESOURCE_SPEED, AfterAdvance, RefreshScales, crate::room_speed::multi_resource_speed_enabled => crate::room_speed::enable_multi_resource_speed),
    step!(BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE, AfterAdvance, RefreshScales, crate::room_speed::manufacture_trade_gold_scope_enabled => crate::room_speed::enable_manufacture_trade_gold_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE, AfterAdvance, RefreshScales, crate::room_speed::manufacture_formula_speed_scope_enabled => crate::room_speed::enable_manufacture_formula_speed_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE, AfterAdvance, RefreshScales, crate::mood::manufacture_self_cost_elimination_fix_enabled => crate::mood::enable_manufacture_self_cost_elimination_fix),
    step!(BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE, AfterAdvance, RefreshScales, crate::resource_points::facility_level_scope_enabled => crate::resource_points::enable_facility_level_scope),
    step!(BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE, AfterAdvance, RefreshScales, crate::mood::control_training_scope_enabled => crate::mood::enable_control_training_scope),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE, AfterAdvance, RefreshScales, crate::clue::tendency_scope_enabled => crate::clue::enable_tendency_scope),
    step!(BUILDING_ELAPSED_TRADE_ORDER_RARITY, AfterAdvance, KeepScales, crate::trading::order_rarity_enabled => crate::trading::enable_order_rarity),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_ROSTER, AfterAdvance, RefreshScales, crate::mood::control_faction_roster_enabled => crate::mood::enable_control_faction_roster),
    Milestone {
        version: BUILDING_ELAPSED_SKILL_DATA_FIXES,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: crate::building_skills::skill_data_fixes_enabled,
        activate: |player, package, ts| {
            crate::manufacture::backfill_warehouse_capacity(player, package)?;
            crate::building_skills::enable_skill_data_fixes(player, ts)?;
            Ok(())
        },
    },
    Milestone {
        version: BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: crate::manufacture::construction_warehouse_enabled,
        activate: |player, package, ts| {
            crate::manufacture::enable_construction_warehouse(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_HIRE_TIRED_WORK, AfterAdvance, RefreshScales, crate::accrue::hire_tired_work_enabled => crate::accrue::enable_hire_tired_work),
    step!(BUILDING_ELAPSED_MANUFACTURE_STAFFING, AfterAdvance, RefreshScales, crate::manufacture::staffing_timeline_enabled => crate::manufacture::enable_staffing_timeline),
    step!(BUILDING_ELAPSED_PRODUCTION_IDLE, BeforeAdvance, RefreshScales, crate::trading::production_idle_enabled => crate::trading::enable_production_idle),
];

const _: () = assert!(MILESTONES.len() <= u64::BITS as usize);

pub(super) struct ActivationPlan<'a> {
    pending: u64,
    package: Option<&'a Package>,
}

impl<'a> ActivationPlan<'a> {
    pub(super) fn collect(
        player: &mut PlayerState,
        package: Option<&'a Package>,
        version: u8,
    ) -> Self {
        let mut pending = 0;
        if package.is_some() {
            for (i, step) in MILESTONES.iter().enumerate() {
                if version >= step.version && !(step.enabled)(player) {
                    pending |= 1 << i;
                }
            }
        }
        Self { pending, package }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending == 0
    }

    pub(super) fn refresh_scales(&self, same_time: bool) -> bool {
        self.steps().any(|step| match step.projection {
            KeepScales => false,
            RefreshScales => true,
            RefreshAtSameTime => same_time,
        })
    }

    pub(super) fn before_advance(&self, player: &mut PlayerState, ts: i64) -> Result<()> {
        self.apply(BeforeAdvance, player, ts)
    }

    pub(super) fn after_advance(&self, player: &mut PlayerState, ts: i64) -> Result<()> {
        self.apply(AfterAdvance, player, ts)
    }

    fn steps(&self) -> impl Iterator<Item = &'static Milestone> + '_ {
        MILESTONES
            .iter()
            .enumerate()
            .filter_map(move |(i, step)| (self.pending & (1 << i) != 0).then_some(step))
    }

    fn apply(&self, phase: Phase, player: &mut PlayerState, ts: i64) -> Result<()> {
        if let Some(package) = self.package {
            for step in self.steps().filter(|step| step.phase == phase) {
                (step.activate)(player, package, ts)?;
            }
        }
        Ok(())
    }
}
