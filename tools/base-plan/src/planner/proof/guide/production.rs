use std::collections::BTreeSet;

use anyhow::Result;
use dtnext_state::PlayerState;

use super::super::{current_formula, room_ids, GOLD_BAR};
use super::swaps::Swaps;
use super::{
    control_room, push_unique, room_speed, shift_ap, with_opening, Action, Candidates, Line,
    ManufactureSpeedCeiling, Model, Room, Shift,
};

impl Candidates {
    // 中枢技能可能需要搭档，单换一人测不到组合收益。
    pub(super) fn production(
        &mut self,
        model: &Model<'_>,
        sample: &mut PlayerState,
        shift: Shift,
        profile: Option<&ManufactureSpeedCeiling>,
        swaps: &Swaps,
    ) -> Result<Vec<Line>> {
        let Some((profile, control)) = profile.zip(control_room(model)) else {
            return Ok(Vec::new());
        };
        let variants = production_teams(model, sample, shift, profile, control)?;
        let paired = swaps.paired_orders(model);
        let mut coordinated = Vec::new();
        let mut rotations = Vec::new();
        if let Some(variant) = variants.get(1) {
            for first in std::iter::once(&self.base)
                .chain(&paired)
                .chain(&swaps.premium)
            {
                let mut line = with_opening(first, variant);
                coordinated.push(line.clone());
                if line.len() > 1 {
                    prepare_rotation(model, &mut line, variant);
                    rotations.push(line.clone());
                }
                if let Some(gold) = &model.gold_formula {
                    for room in model
                        .rooms
                        .iter()
                        .filter(|r| r.production.options.contains(gold))
                    {
                        line[0].push(Action::Formula(room.id.clone(), gold.clone(), None));
                    }
                    coordinated.push(line);
                }
            }
        }
        // 少做一次换方可能多收一批记录。与转产赤金的方案共用同一首班结果。
        for i in 0..rotations.len() {
            let mut keep = rotations[i].clone();
            keep_opening_recipe(&mut keep);
            if keep != rotations[i] {
                rotations.push(keep);
            }
        }
        for (i, variant) in variants.into_iter().enumerate() {
            if i == 1 {
                self.lines.append(&mut coordinated);
            }
            for first in std::iter::once(&self.base).chain(&swaps.premium) {
                if self.lines.len() >= self.limit {
                    break;
                }
                let mut line = with_opening(first, &variant);
                self.lines.push(line.clone());
                if line.len() > 1 {
                    keep_opening_recipe(&mut line);
                    push_unique(&mut self.lines, line);
                }
            }
        }
        Ok(rotations)
    }
}

fn prepare_rotation(model: &Model<'_>, line: &mut Line, variant: &[Action]) {
    line[0].retain(|a| match a {
        Action::Assign(slot, _) if !variant.contains(a) => !model
            .rooms
            .iter()
            .any(|r| r.id == *slot && r.kind == "MANUFACTURE"),
        _ => true,
    });
    for actions in &mut line[1..] {
        actions.retain(|a| !matches!(a, Action::Assign(..)));
    }
}

fn keep_opening_recipe(line: &mut Line) {
    for actions in &mut line[1..] {
        actions.retain(|a| !matches!(a, Action::Formula(..)));
    }
}

fn production_teams(
    model: &Model<'_>,
    sample: &mut PlayerState,
    shift: Shift,
    profile: &ManufactureSpeedCeiling,
    control: &Room,
) -> Result<Vec<Vec<Action>>> {
    let mut crew = profile.control.clone();
    for id in room_ids(sample, &control.id) {
        if crew.len() < control.seats && !crew.contains(&id) {
            crew.push(id);
        }
    }
    let mut reserved: BTreeSet<_> = crew.iter().copied().collect();
    let mut factories = Vec::new();
    for r in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
        if r.auto_assignment
            && current_formula(sample, &r.id)
                .and_then(|id| model.formulas.get(&id))
                .is_some_and(|f| f.item_id == GOLD_BAR)
        {
            factories.push(r);
        } else {
            reserved.extend(room_ids(sample, &r.id));
        }
    }
    factories.sort_by_key(|r| room_speed(sample, r));
    let preferred = gold_producers(model, sample, shift, profile, &reserved)?;
    let mut variants = vec![vec![Action::Assign(control.id.clone(), crew)]];
    // 自动化会清空同站的普通加成，必须把按设施数量加成的干员一起放进去。
    if let Some(r) = factories.first() {
        let group: Vec<_> = profile
            .automation
            .iter()
            .copied()
            .filter(|id| !reserved.contains(id))
            .take(r.seats)
            .collect();
        if group.len() == r.seats {
            let mut joint = variants[0].clone();
            joint.push(Action::Assign(r.id.clone(), group));
            variants.push(joint);
        }
    }
    let mut available = preferred.into_iter();
    let mut next = variants[0].clone();
    for r in factories {
        let team: Vec<_> = available.by_ref().take(r.seats).collect();
        if team.len() < r.seats {
            break;
        }
        next.push(Action::Assign(r.id.clone(), team));
        variants.push(next.clone());
    }
    Ok(variants)
}

fn gold_producers(
    model: &Model<'_>,
    sample: &mut PlayerState,
    shift: Shift,
    profile: &ManufactureSpeedCeiling,
    reserved: &BTreeSet<i64>,
) -> Result<Vec<i64>> {
    let mut preferred = Vec::new();
    for &id in &profile.production {
        let key = id.to_string();
        if sample
            .get_f64(&["building", "chars", &key, "ap"])
            .unwrap_or_default()
            < shift_ap(shift)
            || reserved.contains(&id)
        {
            continue;
        }
        let buffs = model.operator_buffs(sample, &key, "MANUFACTURE")?;
        if buffs.iter().any(|b| b.description.contains("归零")) {
            continue;
        }
        if buffs
            .iter()
            .any(|b| b.targets.iter().any(|t| t == "F_GOLD"))
        {
            preferred.push(id);
        }
    }
    Ok(preferred)
}
