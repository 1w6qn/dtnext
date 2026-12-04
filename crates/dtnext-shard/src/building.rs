//! 分片基建接入：工作坊任务投影和客户端推送。

pub(super) mod timed;

use std::collections::HashMap;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_rules::{CharNameIndex, ItemCatalog, SynthesisOutcome, WorkshopFormula, WorkshopRng};
use dtnext_state::PlayerState;

pub(super) use dtnext_rules::building_timeline::{fast_forward, tick_elapsed, tick_manufacture, BuildingTickResources};

pub(super) fn is_stationed_instance(player: &mut PlayerState, target: i64) -> bool {
    player
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
        .iter()
        .any(|slot| {
            player
                .get(&["building", "roomSlots", slot, "charInstIds"])
                .and_then(|ids| ids.as_array().cloned())
                .is_some_and(|ids| ids.iter().any(|id| id.as_i64() == Some(target)))
        })
}

/// 实时和 WAL 共享随机计划、产出和任务事件；旧记录不额外推进基建时钟。
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_workshop(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    bonus: &HashMap<String, Vec<String>>,
    items: &ItemCatalog,
    names: &CharNameIndex,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
    version: i64,
) -> Result<SynthesisOutcome, dtnext_rules::RuleError> {
    let event_time = now;
    let clock = if version >= 2 {
        dtnext_rules::accrue::building_clock(state)
    } else {
        None
    };
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        dtnext_rules::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(plan) = dtnext_rules::plan_workshop_synthesis(
        state,
        formulas,
        bonus,
        items,
        names,
        package,
        formula_id,
        times,
        rng,
        version,
    )? else {
        return Ok(SynthesisOutcome::default());
    };
    let outcome = dtnext_rules::apply_workshop_synthesis(state, package, event_time, &plan)?;
    if version >= 4 {
        dtnext_rules::workshop_synth::enable_fixed_workshop_charge(state, now)?;
        if version >= 5 {
            dtnext_rules::workshop_synth::enable_workshop_bonus_decode(state, now)?;
        }
        dtnext_rules::workshop::apply_workshop_projection(state, package)?;
    }
    let produced = plan.item_count.saturating_mul(plan.applied);
    if produced > 0 {
        let _ = dtnext_rules::mission_on_workshop_synthesis(state, package, &plan.item_id, produced);
    }
    if !plan.bonus.is_empty() {
        let _ = dtnext_rules::mission_on_workshop_ex_bonus(state, package);
    }
    if plan.applied > 0 {
        dtnext_rules::medal_progress::settle_event_counter_medals(
            state, package, now, "BuildingWorkshopSynthesisGroupByID",
        )?;
        if clock.is_some() {
            dtnext_rules::recompute_char_scales_at(state, Some(package), now)?;
        }
    }
    Ok(outcome)
}

pub(super) fn batch_push(path: &str, num: usize) -> Option<Vec<u8>> {
    (num > 0).then(|| serde_json::json!([{"path":path,"payload":{"num":num}}]).to_string().into_bytes())
}

pub(super) fn assist_favor_push(ids: impl IntoIterator<Item = i64>) -> Option<Vec<u8>> {
    let messages: Vec<_> = ids.into_iter().map(|id| serde_json::json!({
        "path":"buildingAssistFullFavor","payload":{"charInstId":id},
    })).collect();
    (!messages.is_empty()).then(|| serde_json::Value::Array(messages).to_string().into_bytes())
}

impl super::ShardWorker {
    pub(super) fn refresh_building_push(
        &mut self, uid: &str, ts: i64,
    ) -> Result<Option<bytes::Bytes>, super::ShardError> {
        if self.resources.package.is_none() {
            return Ok(None);
        }
        let resources = self.resources.clone();
        let reply = self.commit_user_request_checked(uid, ts, super::persist::OP_BUILDING_PUSH_REFRESH,
            |player, package| {
                let messages = match package {
                    Some(package) => dtnext_rules::building_push::refresh(
                        &mut player.player, package, ts, &resources.workshop_formulas,
                    )?,
                    None => Vec::new(),
                };
                Self::tower_bytes(if messages.is_empty() { Vec::new() } else {
                    serde_json::to_vec(&messages).map_err(|e| super::ShardError::internal(e.to_string()))?
                })
            },
        )?;
        Ok((!reply.bytes.is_empty()).then_some(reply.bytes))
    }
}
