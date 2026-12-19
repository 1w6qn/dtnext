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
    seed_paradox_progress(&mut draft, package, now)?;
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

/// The full template authors unlock/clear state, just like main story stages.
/// Handbooks use a second native progress row. Keep both in sync so the
/// published first-clear award is already accounted for in any later play.
/// Neither row asserts battle counters, timestamps, a ticket or a replay.
fn seed_paradox_progress(state: &mut PlayerState, package: &Package, now: i64) -> Result<usize, RuleError> {
    use dtnext_rules_core::{
        stage::{paradox_meta, COMPLETE_STATE},
        tables::{DATA_UNLOCK_TYPE_ENUM, HANDBOOK_STAGE_CONTAINER, HANDBOOK_TABLE},
    };
    use dtnext_state::{DungeonStageEntry, DungeonStageField};
    use serde_json::{json, Value};
    use std::collections::{BTreeMap, BTreeSet};

    let mut keys = package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER).unwrap_or_default();
    keys.sort_unstable();
    let mut candidates = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for character in &keys {
        let Some(row) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, character)
            else { continue; };
        let Some(stage) = row.str("StageId").filter(|id| id.starts_with("mem_")) else { continue; };
        if candidates.insert(stage, character).is_some() {
            duplicates.insert(stage);
        }
    }
    let mut draft = state.fork();
    let mut seeded = 0;
    for (stage, character) in candidates {
        if duplicates.contains(stage) { continue; }
        let Some(record) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, character)
            else { continue; };
        if record.str("CharId") != Some(character.as_str())
            || record.str("LevelId").is_none_or(str::is_empty)
            || record.i64("StageGetTime").is_some_and(|time| time > now)
        {
            continue;
        }
        if record.list("UnlockParam").is_some_and(|conditions| (0..conditions.len()).any(|index| {
            conditions.table(index).is_none_or(|condition| {
                let kind = condition.i64("UnlockType")
                    .and_then(|ty| package.enum_name(DATA_UNLOCK_TYPE_ENUM, ty));
                kind != Some("AWAKE") || !["UnlockParam1", "UnlockParam2"].iter().all(|field| {
                    condition.str(field).and_then(|value| value.trim().parse::<i64>().ok())
                        .is_some_and(|value| value >= 0)
                })
            })
        })) {
            continue;
        }

        let Some(meta) = paradox_meta(package, stage) else { continue; };
        if meta.char_id.as_str() != character.as_str() { continue; }
        let Some(instance) = catalog::owned_instance(&mut draft, character) else { continue; };
        let char_path = ["troop", "chars", &instance];
        let Some(profile) = draft.get(&char_path) else { continue; };
        if profile["charId"].as_str() != Some(character.as_str())
            || profile["evolvePhase"].as_i64().is_none_or(|phase| phase < meta.unlock_phase)
            || profile["level"].as_i64().is_none_or(|level| level < meta.unlock_level)
        {
            continue;
        }
        if record.list("RewardItem").is_some_and(|items| items.len() != meta.rewards.len()) {
            continue;
        }

        let path = ["troop", "addon", character.as_str(), "stage", stage];
        let addon = draft.get(&path);
        let addon_complete = addon.as_ref().and_then(|value| value["state"].as_i64())
            .is_some_and(|value| value >= COMPLETE_STATE);
        let existing = draft.dungeon_stage_entry(stage)?;
        let stage_complete = existing.as_ref().and_then(|entry| entry.get(DungeonStageField::State))
            .is_some_and(|value| value >= COMPLETE_STATE);
        if addon_complete && stage_complete { continue; }
        if !addon_complete && !stage_complete {
            crate::grant_rewards(&mut draft, Some(package), now, &meta.rewards)?;
        }
        if !addon_complete {
            let mut row = addon.unwrap_or_else(|| json!({
                "fts": -1, "rts": -1, "startTimes": 0, "completeTimes": 0,
                "state": 0, "startTime": 2
            }));
            let object = row.as_object_mut().ok_or_else(||
                RuleError::internal("invalid native handbook stage in full template"))?;
            object.insert("state".into(), Value::from(COMPLETE_STATE));
            draft.set_value(&path, row)?;
        }
        if !stage_complete {
            let mut entry = existing.unwrap_or_else(|| DungeonStageEntry::new(stage));
            entry.set(DungeonStageField::State, COMPLETE_STATE);
            draft.put_dungeon_stage_entry(entry)?;
        }
        seeded += 1;
    }
    *state = draft;
    Ok(seeded)
}

#[cfg(test)]
mod paradox_tests {
    use super::*;
    use dtnext_rules_core::{
        stage::paradox_meta,
        tables::{HANDBOOK_STAGE_CONTAINER, HANDBOOK_TABLE},
    };
    use dtnext_state::{DungeonStageField, WalletCurrency};
    use serde_json::{json, Map, Value};

    #[test]
    #[ignore = "requires the real CN 2.8.01 content package"]
    fn authored_paradox_completes_eligible_handbooks_without_faking_battles() -> Result<(), RuleError> {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap())?;
        let now = 1_797_664_200;
        let mut full = PlayerState::default_minimal();
        let roster = super::super::maxed_roster(&package, now)?;
        let chars: Map<_,_> = roster.into_iter().enumerate().map(|(index, (_, profile))| {
            ((index+1).to_string(), profile)
        }).collect();
        full.set_value(&["troop","chars"], Value::Object(chars))?;
        let before = full.wallet_balance(WalletCurrency::DiamondShard);
        let mut eligible = 0usize;
        let mut reward = 0i64;
        let mut locked = None;
        for character in package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER).unwrap() {
            let row = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &character).unwrap();
            let Some(stage) = row.str("StageId") else { continue; };
            let Some(meta) = paradox_meta(&package, stage) else { continue; };
            let owned = catalog::owned_instance(&mut full, &character).and_then(|id|{
                full.get(&["troop","chars",&id])
            });
            if meta.unlock_ts > now || !owned.is_some_and(|profile| {
                profile["evolvePhase"].as_i64().unwrap_or(0) >= meta.unlock_phase &&
                    profile["level"].as_i64().unwrap_or(0) >= meta.unlock_level
            }) {
                if locked.is_none() { locked = Some((character, stage.to_owned())); }
                continue;
            }
            assert!(!full.contains(&["troop","addon",&character,"stage",stage]));
            eligible += 1;
            reward += meta.rewards.iter().filter(|item| item.item_type == "DIAMOND_SHD")
                .map(|item| item.count).sum::<i64>();
        }
        let actual = seed_paradox_progress(&mut full, &package, now)?;
        eprintln!("e79 paradox eligible={eligible}; authored={actual}; first-clear currency={reward}");
        assert!(eligible > 300);
        assert_eq!(actual, eligible);
        assert_eq!(full.wallet_balance(WalletCurrency::DiamondShard), before+reward);
        let mut shown = 0;
        for character in package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER).unwrap() {
            let row = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &character).unwrap();
            let Some(stage) = row.str("StageId") else { continue; };
            let Some(entry) = full.get(&["troop","addon",&character,"stage",stage]) else { continue; };
            assert_eq!(entry["state"], json!(3));
            assert_eq!(entry["completeTimes"], json!(0));
            assert_eq!(full.dungeon_stage(stage, DungeonStageField::State), Some(3));
            assert_eq!(full.dungeon_stage(stage, DungeonStageField::HasBattleReplay), Some(0));
            assert_eq!(full.dungeon_stage(stage, DungeonStageField::CompleteTimes), Some(0));
            shown += 1;
        }
        assert_eq!(shown, eligible);
        assert!(!full.contains(&["dnExt","battle","pendingBattle"]));
        if let Some((character, stage)) = locked {
            assert!(!full.contains(&["troop","addon",&character,"stage",&stage]));
        }
        let snapshot = full.to_bytes();
        assert_eq!(seed_paradox_progress(&mut full, &package, now)?, 0);
        assert_eq!(full.to_bytes(), snapshot);
        let mut beginner = super::super::save_template(super::super::SaveTemplate::NewPlayer, Some(&package), now)?;
        assert_eq!(seed_paradox_progress(&mut beginner, &package, now)?, 0);
        assert!(beginner.object_keys(&["troop","addon"]).unwrap_or_default().is_empty());
        Ok(())
    }
}
