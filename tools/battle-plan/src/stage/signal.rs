use super::{Catalog, Stage, presets::Presets, setup};
use crate::rules::DeviceEffect;
use anyhow::{Context, Result, ensure};
use dtnext_data::{Record, record::key_values};
use std::collections::BTreeSet;

const DEVICE: &str = "trap_346_msos";
const BRANCH: &str = "predefined_character";

// msos_s1[summon_character] 在效果开始时推进一次该分支。其余分支不能推断为求援。
pub(super) fn prepare(
    c: &Catalog,
    row: Record<'_>,
    buf: &[u8],
    preset: &mut Presets<'_>,
) -> Option<Vec<usize>> {
    let mut devices = preset
        .token_insts
        .iter()
        .filter(|p| !p.hidden && p.id == DEVICE);
    let device = devices.next()?;
    if devices.next().is_some()
        || device.skill_id.as_deref() != Some("sktok_msos_1")
        || c.pkg.release.as_ref()?.client_version.as_deref() != Some("2.8.01")
        || row.list("Branches")?.len() != 1
        || preset.fixed
    {
        return None;
    }
    let (name, branch) = key_values(row.list("Branches")).into_iter().next()?;
    if name != BRANCH || branch.list("Phases")?.len() != 1 {
        return None;
    }
    let phase = branch.records("Phases").next()?;
    if phase.f32("PreDelay").unwrap_or_default() != 0. {
        return None;
    }
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    let mut positions = BTreeSet::new();
    for action in phase.records("Actions") {
        let flags = c.layout.flags(buf, action).ok()?;
        let key = action.nonempty_str("Key")?;
        if action.i64("ActionType")? != 6
            || action.i64("Count")? != 1
            || action.f32("PreDelay").unwrap_or_default() != 0.
            || flags.random
            || flags.hidden.is_some()
        {
            return None;
        }
        let mut matching = preset
            .character_insts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alias.as_deref() == Some(key));
        let (index, p) = matching.next()?;
        let position = p.position?;
        if matching.next().is_some()
            || !p.hidden
            || p.scheduled
            || p.member.is_none()
            || !seen.insert(&p.id)
            || !positions.insert((position.row, position.col))
            || position.facing.is_none()
        {
            return None;
        }
        order.push(index);
    }
    if order.is_empty() {
        return None;
    }
    for &index in &order {
        let p = &mut preset.character_insts[index];
        p.on_signal = true;
        preset.gaps.extend(
            p.gaps
                .iter()
                .map(|reason| format!("predefined:{}:{reason}", p.id)),
        );
    }
    Some(order)
}

pub(super) fn bind(
    stage: &mut Stage,
    preset: &Presets<'_>,
    order: Option<Vec<usize>>,
) -> Result<()> {
    let Some(signal) = stage.rules.devices.values_mut().find(|d| d.id == DEVICE) else {
        ensure!(order.is_none(), "missing_support_device");
        return Ok(());
    };
    let DeviceEffect::Support { formation } = &mut signal.effect else {
        anyhow::bail!("missing_support_effect")
    };
    let Some(order) = order else {
        stage
            .warnings
            .insert("support_signal_branch_not_simulated".into());
        return Ok(());
    };
    for index in order {
        let p = &preset.character_insts[index];
        let op = stage
            .ops
            .iter()
            .rposition(|o| o.predefined_key.as_deref() == Some(p.key()))
            .with_context(|| format!("unresolved_support_operator:{}", p.id))?;
        stage.reserved.insert(op);
        formation.push(setup::placement(p, op, &stage.board)?);
    }
    stage.warnings.remove("conditional_branches_not_simulated");
    stage
        .warnings
        .insert("support_signal_branch_timing_unverified".into());
    Ok(())
}
