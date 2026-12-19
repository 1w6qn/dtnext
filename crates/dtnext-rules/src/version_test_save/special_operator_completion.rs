use dtnext_data::Package;
use dtnext_rules_core::{
    character::{CHARACTER_TABLE, CHARS_CONTAINER},
    mission::{load_mission, mission_node, target_of, MissionTarget, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED},
    special_operator::{self as catalog, NODE_TYPE, TABLE},
};
use dtnext_state::PlayerState;

use crate::{mission, mission_progress, special_operator, RuleError};

const TRAINING: &str = "SPECIAL_OPERATOR";
const WEEKLY: &str = "SPECIAL_OPERATOR_WEEKLY";

/// Reconcile the ordinary Special Operator board on the newly built template.
/// A completed Roguelike run is a gameplay record, not a starting entitlement:
/// no run, battles, AP debits or receiving operator are synthesized.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut draft = state.fork();
    mission_progress::sync_special_training(&mut draft, package)?;
    mission_progress::sync_special_weekly(&mut draft, package, now)?;

    // Just like the native confirmation endpoint, use the standard public
    // task vector and owned/operator prerequisites. Only the fresh template
    // receives a completed starting vector; no run aggregates are fabricated.
    loop {
        let mut advanced = false;
        for id in draft.object_keys(&["mission", "missions", TRAINING]).unwrap_or_default() {
            let id = id.as_ref();
            let Some(meta) = mission_progress::special_operator_mission(package, id) else { continue };
            let phase = ["mission", "missions", TRAINING, id, "state"];
            if meta.ty != TRAINING
                || draft.get_i64(&phase) != Some(MISSION_STATE_ACTIVE)
                || catalog::owned_instance(&mut draft, &meta.mission_group).is_none()
            {
                continue;
            }
            let mut claim = draft.fork();
            if !mission_progress::special_training_completed(&mut claim, package, &meta.mission_group, id) {
                let target = target_of(&meta);
                if target <= 0 { continue; }
                claim.set_value(
                    &["mission", "missions", TRAINING, id],
                    mission_node(MISSION_STATE_ACTIVE, target, target),
                )?;
            }
            // Native training confirmation grants no XP; it verifies the vector
            // and conditions and records the actual state transition.
            let receipt = mission::confirm_mission(&mut claim, package, now, id)?;
            if receipt.changed && claim.get_i64(&phase) == Some(MISSION_STATE_CLAIMED) {
                draft = claim;
                advanced = true;
            }
        }
        if !advanced { break; }
        mission_progress::sync_special_training(&mut draft, package)?;
    }

    for operator in package.keys(TABLE, "OperatorBasicData").unwrap_or_default() {
        let Some(inst) = catalog::owned_instance(&mut draft, &operator) else { continue };
        let Some(detail) = catalog::detail(package, &operator) else { continue };
        let Some(definitions) = detail.list("NodeUnlockData") else { continue };
        loop {
            let mut advanced = false;
            for i in 0..definitions.len() {
                let Some(node) = definitions.table(i).and_then(|entry| entry.table("Value")) else { continue };
                let Some(id) = node.str("NodeId").filter(|id| !id.is_empty()) else { continue };
                let Some(kind) = node.i64("NodeType").and_then(|n| package.enum_name(NODE_TYPE, n)) else { continue };
                if !matches!(kind, "EVOLVE" | "UNIEQUIP" | "SKILL" | "TALENT" | "MASTER") {
                    continue;
                }
                let Some(character) = draft.get(&["troop", "chars", &inst]) else { continue };
                let owned = draft.get(&["troop", "spOperator", &operator]).unwrap_or_default();
                if catalog::confirmed(package, &owned, &node)
                    || !catalog::reaches(&character, &node)
                    || !catalog::front_satisfied(package, &detail, &owned, &character, &node)
                {
                    continue;
                }
                if node.str("UnlockTaskId").filter(|mission| !mission.is_empty()).is_some_and(|id| {
                    !mission_progress::special_training_completed(&mut draft, package, &operator, id)
                }) {
                    continue;
                }
                advanced |= special_operator::unlock_training_node(&mut draft, package, now, &inst, id)?;
            }
            if !advanced { break; }
        }
    }

    if let Some(completed) = initialize_weekly(&mut draft, package, now)? {
        draft = completed;
    } else {
        // No seeded baseline on unknown cohorts or unsupported recipients.
        // Any real pre-existing ready objective can still use its native claim.
        let ids = draft.object_keys(&["mission", "missions", WEEKLY]).unwrap_or_default();
        for id in ids {
            claim_weekly(&mut draft, package, now, id.as_ref())?;
        }
    }

    *state = draft;
    Ok(())
}

/// For the fresh template only: the weekly board consumes independent task
/// progress, not Run records or receipts. Backsolve a legitimate pre-reward
/// level in the same final phase and close the board through its ordinary
/// claim API. If anything proves incompatible, leave all values untouched.
fn initialize_weekly(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Option<PlayerState>, RuleError> {
    let mut jobs = Vec::new();
    let ids = state.object_keys(&["mission", "missions", WEEKLY]).unwrap_or_default();
    for id in ids {
        let id: &str = id.as_ref();
        let Some(meta) = load_mission(package, id) else { return Ok(None) };
        if meta.ty != WEEKLY || !matches!(meta.template.as_str(), "CostAp" | "Rlv2SettleGame" | "Rlv2SettleGameTimes")
            || state.get_i64(&["mission", "missions", WEEKLY, id, "state"]) != Some(MISSION_STATE_ACTIVE)
            || state.get(&["mission", "missions", WEEKLY, id])
                .and_then(|row| row.pointer("/progress/0/value").and_then(serde_json::Value::as_i64))
                != Some(0)
        {
            return Ok(None);
        }
        let target = target_of(&meta);
        let required = MissionTarget::new(&meta, target).required();
        let Some(total) = meta.rewards.iter().try_fold(0i64, |sum, reward| {
            (reward.item_type == "SO_CHAR_EXP" && reward.count > 0)
                .then_some(reward.count).and_then(|count| sum.checked_add(count))
        }) else { return Ok(None) };
        if target <= 0 || required <= 0 || total <= 0 { return Ok(None); }
        jobs.push((id.to_owned(), target, required, total));
    }
    if jobs.is_empty() { return Ok(None); }
    let Some(total) = jobs.iter().try_fold(0i64, |sum, job| sum.checked_add(job.3)) else { return Ok(None); };
    let Some(recipient) = special_operator::pinned_recipient(state, package) else { return Ok(None); };
    let Some(inst) = catalog::owned_instance(state, &recipient) else { return Ok(None); };
    let level_path = ["troop", "chars", &inst, "level"];
    let exp_path = ["troop", "chars", &inst, "exp"];
    let phase_path = ["troop", "chars", &inst, "evolvePhase"];
    let Some(phase) = state.get_i64(&phase_path).and_then(|phase| usize::try_from(phase).ok()) else { return Ok(None); };
    let Some(cap) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &recipient)
        .and_then(|def| def.list("Phases")).and_then(|phases| phases.table(phase))
        .and_then(|row| row.i64("MaxLevel")).filter(|&level| level > 1)
    else { return Ok(None); };
    if state.get_i64(&level_path) != Some(cap) || state.get_i64(&exp_path) != Some(0) {
        return Ok(None);
    }
    let Some(rows) = catalog::detail(package, &recipient)
        .and_then(|detail| detail.int_lists("SpecialOperatorExpMap"))
    else { return Ok(None); };
    let Some(costs) = rows.get(phase) else { return Ok(None); };
    let Some((level, experience)) = prior_level(costs, cap, total) else { return Ok(None); };

    let mut candidate = state.fork();
    candidate.set_i64(&level_path, level)?;
    candidate.set_i64(&exp_path, experience)?;
    for (id, target, required, xp) in jobs {
        candidate.set_value(
            &["mission", "missions", WEEKLY, &id],
            mission_node(MISSION_STATE_ACTIVE, target, required),
        )?;
        if claim_weekly(&mut candidate, package, now, &id)? != xp {
            return Ok(None);
        }
    }
    if candidate.get_i64(&level_path) != Some(cap) || candidate.get_i64(&exp_path) != Some(0)
        || candidate.get_i64(&phase_path) != Some(phase as i64)
        || special_operator::pinned_recipient(&mut candidate, package).as_deref() != Some(recipient.as_str())
    {
        return Ok(None);
    }
    Ok(Some(candidate))
}

fn prior_level(costs: &[i64], cap: i64, total: i64) -> Option<(i64, i64)> {
    if total <= 0 { return None; }
    let mut remaining = total;
    for level in (1..cap).rev() {
        let cost = *costs.get(usize::try_from(level - 1).ok()?)?;
        if cost <= 0 { return None; }
        if remaining <= cost { return Some((level, cost - remaining)); }
        remaining -= cost;
    }
    None
}

fn claim_weekly(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> Result<i64, RuleError> {
    let phase = ["mission", "missions", WEEKLY, id, "state"];
    if state.get_i64(&phase) != Some(MISSION_STATE_ACTIVE) { return Ok(0); }
    let mut claim = state.fork();
    let result = mission::confirm_mission(&mut claim, package, now, id)?;
    let amount = result.items.iter().filter(|item| item.ty == "SO_CHAR_EXP" && item.count > 0)
        .fold(0i64, |sum, item| sum.saturating_add(item.count));
    if result.changed && amount > 0 && claim.get_i64(&phase) == Some(MISSION_STATE_CLAIMED) {
        *state = claim;
        return Ok(amount);
    }
    Ok(0)
}
