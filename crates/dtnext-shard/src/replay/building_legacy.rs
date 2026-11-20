//! 仅用于重放旧基建时钟记录（op 3、280）。

use std::collections::HashMap;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_rules::{
    accrue_meeting, accrue_passive, accrue_training, BuildingConstants, ClueConstants,
    ManufactFormula, TradingConstants,
};
use dtnext_state::PlayerState;

use super::{Context, Record};
use crate::building::refresh_events;
use crate::building_report::{assist_report_favor_snapshot, assist_report_record_favor};

pub(super) fn replay_sync(ctx: &Context<'_>, state: &mut PlayerState, record: &Record) {
    let favor_before = assist_report_favor_snapshot(state);
    if let Err(err) = tick_legacy(
        state,
        ctx.formulas,
        ctx.constants,
        ctx.trading,
        ctx.clue,
        ctx.package.map(|package| package.as_ref()),
        record.ts,
    ) {
        tracing::warn!(
            seq = record.seq,
            uid = %record.uid,
            error = %err,
            "replay building/sync tick failed; skipping"
        );
    }
    let favor_after = assist_report_favor_snapshot(state);
    assist_report_record_favor(state, record.ts, &favor_before, &favor_after);
}

pub(super) fn replay_elapsed(ctx: &Context<'_>, state: &mut PlayerState, record: &Record) {
    ctx.replay_building_elapsed(state, record, false, 0);
}

/// 旧 WAL 兼容路径：仅用于重放 `OP_BUILDING_SYNC` 记录。
///
/// 实时请求统一走 `tick_elapsed`；这里保留旧的被动项、贸易、训练、会客、制造顺序，
/// 直到历史 WAL 迁移窗口结束。
fn tick_legacy(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    constants: &BuildingConstants,
    trading: &TradingConstants,
    clue: &ClueConstants,
    package: Option<&Package>,
    ts: i64,
) -> Result<bool> {
    // 本端点恒下发完整 building：先标 whole，tick 内的逐标量写入就不再记录脏路径
    // （每 tick 约 800 次写入，省掉这些路径字符串分配与哈希）。
    player.mark_partition_whole("building");
    let accrual = accrue_passive(player, constants, ts)?;
    let warmup_changed = dtnext_rules::accrue_warmup(player, ts)?;
    // 任务事件：干员心情恢复（RecoverCharBaseAp）——参考实现在 _accrueCharAp 里按「本次恢复的干员数」累加。
    let mut mission_touched = 0usize;
    if accrual.ap_recovered > 0 {
        if let Some(package) = package {
            mission_touched += dtnext_rules::mission::on_recover_char_base_ap(
                player,
                package,
                accrual.ap_recovered as i64,
            )?;
        }
    }
    // 贸易站订单按时间模型逐笔生成（与 _accrueTrading 同序：被动项之后、房间倒计时之前）。
    let trading_accrual = dtnext_rules::accrue_trading_with_package(player, trading, package, ts)?;
    // 订单数变化会改变「订单差 → 效率」类技能；仅在真正生成订单时重建一次投影。
    if trading_accrual.orders_generated > 0 {
        if let Some(package) = package {
            dtnext_rules::recompute_char_scales_at(player, Some(package), ts)?;
        }
    }
    // 训练室专精进度（与领取请求前的按需结算同语义）。
    let training_accrual = accrue_training(player, ts)?;
    // 会客室线索搜集进度（官方 20 小时/份，含等级/氛围/干员/后勤技能加成与满库滞留）。
    let meeting_accrual = accrue_meeting(player, package, clue, ts)?;
    let share_changed = dtnext_rules::meeting_board::accrue_info_share(player, package, ts)?;
    let changed = warmup_changed
        || mission_touched > 0
        || accrual.changed()
        || trading_accrual.changed()
        || training_accrual.changed()
        || meeting_accrual.changed
        || share_changed;
    Ok(refresh_events(player, formulas, trading, ts, false, package)? || changed)
}
