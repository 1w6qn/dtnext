//! 将房间心情投影与训练、回收、联络、线索等设施时间线同步。

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;

pub use dtnext_rules_base::mood::*;

struct Facilities<'a> {
    package: &'a Package,
    now: i64,
}

impl FacilityActivity for Facilities<'_> {
    fn manufacture_idle(&self, state: &mut PlayerState, slot: &str) -> Result<bool, RuleError> {
        crate::manufacture::idle(state, self.package, slot, self.now)
    }

    fn recycling(&self, state: &mut PlayerState, slot: &str) -> bool {
        crate::recycle::working(state, self.package, slot, self.now)
    }

    fn hire_stock_full(&self, state: &mut PlayerState, slot: &str) -> bool {
        crate::accrue::hire_stock_full(state, self.package, slot)
    }

    fn project_workshop(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        crate::workshop::apply_workshop_projection(state, self.package)?;
        Ok(())
    }
}

/// 工作房档位为基础消耗加人数、房间减免，再扣自身技能消耗。训练室按专精单独结算。
/// 缺少内容包时跳过，避免用基础值覆盖技能修正。换班时每名在岗干员只解析一次技能。
pub fn recompute_char_scales_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, package, now, true)
}

/// 贸易方案手动设置的库存上限不能被自动房间投影覆盖。
pub fn refresh_trade_solution_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, Some(package), now, false)
}

fn recompute_char_scales_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    project_room_outputs: bool,
) -> Result<MoodOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(MoodOutcome::default());
    };
    crate::specialization::reconcile_training_staffing(state, package)?;
    let facilities = Facilities { package, now };
    let Some(MoodProjection { outcome, active, room_slots, highest_per_slot }) =
        project_mood(state, package, now, project_room_outputs, &facilities)?
    else {
        return Ok(MoodOutcome::default());
    };
    if highest_per_slot {
        crate::accrue::project_labor_speed(state)?;
        if now > 0 {
            crate::accrue::refresh_hire_timeline(state, package, now)?;
        }
    }
    crate::recycle::project(state, package, now, &active)?;
    // 训练 speed 是独立叶子，随房间 speed（含中枢训练加成）变化时同步刷新。
    crate::specialization::refresh_training_speeds(state, now)?;

    // 资源点房间投影（官方线格式把技能产出落在持有者所在房间的 buff.point）。
    crate::resource_points::write_from_active(state, &room_slots, &active, Some(package))?;
    crate::clue::tendency::reconcile(state, &room_slots, &active, now)?;

    Ok(outcome)
}
