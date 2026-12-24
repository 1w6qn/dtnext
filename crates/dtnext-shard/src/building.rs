use anyhow::Result;
use dtnext_data::Package;
use dtnext_rules::{SynthesisOutcome, WorkshopRng};
use dtnext_state::PlayerState;

use crate::resources::ShardResources;
use crate::{anyhow_to_shard, PlayerWorker, ShardError, ShardResult, ShardWorker};

pub(super) fn is_stationed_instance(player: &mut PlayerState, target: i64) -> bool {
    player
        .object_rows(&["building", "roomSlots"])
        .is_some_and(|mut rooms| {
            rooms.any(|(_, room)| {
                let Some(serde_json::Value::Array(ids)) = room.get_value("charInstIds") else {
                    return false;
                };
                ids.iter().any(|id| id.as_i64() == Some(target))
            })
        })
}

pub(super) fn apply_workshop(
    state: &mut PlayerState,
    resources: &ShardResources,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
) -> Result<SynthesisOutcome, dtnext_rules::RuleError> {
    let event_time = now;
    let clock = dtnext_rules::accrue::building_clock(state);
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        dtnext_rules::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(plan) = dtnext_rules::plan_workshop_synthesis(
        state,
        &resources.workshop_formulas,
        &resources.workshop_bonus,
        &resources.item_catalog,
        &resources.char_names,
        package,
        formula_id,
        times,
        rng,
    )?
    else {
        return Ok(SynthesisOutcome::default());
    };
    let outcome = dtnext_rules::apply_workshop_synthesis(state, package, event_time, &plan)?;
    dtnext_rules::workshop_synth::enable_fixed_workshop_charge(state, now)?;
    dtnext_rules::workshop_synth::enable_workshop_bonus_decode(state, now)?;
    dtnext_rules::workshop::apply_workshop_projection(state, package)?;
    if outcome.gained > 0 {
        dtnext_rules::mission_on_workshop_synthesis(state, package, &plan.item_id, outcome.gained)?;
    }
    if !plan.bonus.is_empty() {
        dtnext_rules::mission_on_workshop_ex_bonus(state, package)?;
    }
    if plan.applied > 0 {
        dtnext_rules::medal_progress::settle_counter_medals(
            state,
            package,
            now,
            "BuildingWorkshopSynthesisGroupByID",
        )?;
        if clock.is_some() {
            dtnext_rules::recompute_char_scales_at(state, Some(package), now)?;
        }
    }
    Ok(outcome)
}

pub(super) fn batch_push(path: &str, num: usize) -> Option<Vec<u8>> {
    (num > 0).then(|| {
        serde_json::json!([{"path":path,"payload":{"num":num}}])
            .to_string()
            .into_bytes()
    })
}

pub(super) fn assist_favor_push(ids: impl IntoIterator<Item = i64>) -> Option<Vec<u8>> {
    let messages: Vec<_> = ids
        .into_iter()
        .map(|id| {
            serde_json::json!({
                "path":"buildingAssistFullFavor","payload":{"charInstId":id},
            })
        })
        .collect();
    (!messages.is_empty()).then(|| serde_json::Value::Array(messages).to_string().into_bytes())
}

fn initialize_current_building_skill_scope(
    player: &mut PlayerState,
    resources: &ShardResources,
    now: i64,
) -> Result<(), ShardError> {
    if resources.package.is_none() {
        return Ok(());
    }
    dtnext_rules::building_timeline::tick_elapsed(
        player,
        resources.building_tick(),
        now,
        dtnext_rules::building_timeline::CURRENT_VERSION,
    )
    .map(|_| ())
    .map_err(anyhow_to_shard)
}

impl ShardWorker {
    pub(super) fn commit_building_scope_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        scope_inst: Option<i64>,
        action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, op, move |staged, package| {
            if scope_inst.is_some_and(|id| !is_stationed_instance(&mut staged.player, id))
                || package.is_none()
            {
                return action(staged, package);
            }

            let original = staged.player.fork();
            initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
            let after_tick = staged.player.version();
            let reply = action(staged, package)?;
            // 业务未改变状态时，撤销单独的基建结算并按原状态重新生成回包。
            if after_tick != original.version() && staged.player.version() == after_tick {
                staged.player = original;
                return action(staged, package);
            }
            Ok(reply)
        })
    }
    pub(super) fn commit_recycle_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_event_request(uid, now, op, |staged, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("content package unavailable"))?;
            action(staged, package)
        })
    }
    pub(super) fn commit_timed_building_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &ShardResources) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_event_request(uid, now, op, move |staged, _| {
            initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
            action(staged, &resources)
        })
    }
}
