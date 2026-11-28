//! 基建响应按设施职责组织，共用结算前的时间推进。

mod construction;
mod manufacture;
mod social;
mod staffing;
mod trading;
mod training;
mod workshop;

use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_rules::RuleError;

impl PlayerWorker {
    fn accrue_before_building_action(&mut self, ts: i64) -> Result<bool, RuleError> {
        let package = self.package.as_deref();
        let timed = package.is_some() && dtnext_rules::accrue::building_clock(&mut self.player).is_some();
        if timed {
            dtnext_rules::accrue::accrue_building_outputs_to(&mut self.player, package, ts)?;
        }
        Ok(timed)
    }

    /// 模块 #2：/building/buyLabor —— 费用不足/手数非法时按参考实现返回空 delta（200）。
    pub(crate) fn buy_labor_response(
        &mut self,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
    ) -> ShardResult {
        let outcome = dtnext_rules::labor::buy_labor_at(
            &mut self.player, self.package.as_deref(), now, buy_count, cost_ap,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            ap_spent = outcome.ap_spent,
            diamond_spent = outcome.diamond_spent,
            labor_gained = outcome.labor_gained,
            labor_value = outcome.labor_value,
            "buyLabor"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::buy_labor_body(part.as_bytes())),
            gzip: false,
        })
    }
}
