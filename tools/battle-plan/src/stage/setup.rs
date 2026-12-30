use super::presets::{Preset, Presets};
use crate::{OperatorPool, map::Board, roster::Operator, sim::Pick, source::Catalog};
use anyhow::{Context, Result, ensure};
use dtnext_data::resources::sha256;
use dtnext_rules_core::character;
use std::collections::BTreeMap;

pub(super) fn roster(
    c: &Catalog,
    preset: &Presets<'_>,
    original: &OperatorPool,
    no_characters: bool,
) -> Result<Option<OperatorPool>> {
    if !preset.fixed
        && !preset.character_insts.iter().any(|p| p.available())
        && !preset.character_cards.iter().any(|p| p.scheduled)
    {
        return Ok(None);
    }
    let mut pool = OperatorPool::from_presets(&c.pkg, preset, no_characters)?;
    if !preset.fixed {
        let has_preplaced = |id: &str| {
            preset
                .character_insts
                .iter()
                .chain(preset.character_cards.iter().filter(|p| p.scheduled))
                .any(|p| {
                    p.available()
                        && !p.on_signal
                        && character::base_char_id(&p.id) == character::base_char_id(id)
                })
        };
        let presets = std::mem::take(&mut pool.ops);
        pool.ops.extend(
            original
                .ops
                .iter()
                .filter(|op| !has_preplaced(&op.member.id))
                .cloned(),
        );
        // 同一干员的自带卡和求援实例保留各自的养成参数。稳定排序后自带卡始终在前。
        pool.ops.extend(presets);
        pool.ops.sort_by(|a, b| a.member.id.cmp(&b.member.id));
        pool.omitted.extend(
            original
                .omitted
                .iter()
                .filter(|(id, _)| !has_preplaced(id))
                .map(|(id, reason)| (id.clone(), reason.clone())),
        );
        pool.max_base = original.max_base;
        pool.maxed = original.maxed;
        pool.hash = sha256(&serde_json::to_vec(&(
            "predefined+roster",
            &pool.hash,
            &original.hash,
        ))?);
    }
    Ok(Some(pool))
}

pub(super) fn placement(p: &Preset, op: usize, board: &Board) -> Result<Pick> {
    let pos = p.position.context("missing_preplaced_position")?;
    Ok(Pick {
        op,
        cell: board
            .cell(pos.row, pos.col)
            .context("preplaced_cell_out_of_bounds")?,
        dir: pos.facing.context("unsupported_preplaced_facing")?,
    })
}

pub(super) fn positions(
    preset: &Presets<'_>,
    board: &Board,
    ops: &[Operator],
) -> Result<Vec<Pick>> {
    preset
        .character_insts
        .iter()
        .filter(|p| !p.hidden)
        .map(|p| {
            let op = ops
                .iter()
                .position(|op| op.predefined_key.as_deref() == Some(p.key()))
                .with_context(|| format!("unsupported_preplaced_operator:{}", p.id))?;
            placement(p, op, board)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Assignment {
    Obstacle {
        action: usize,
        active: bool,
    },
    WaitFragment {
        base: bool,
    },
    BattleEvent {
        action: usize,
    },
    Unlock {
        op: usize,
    },
    Place {
        op: usize,
        cell: u16,
        dir: crate::Facing,
    },
    Withdraw {
        op: usize,
        cell: u16,
    },
    Hangar {
        cell: u16,
        active: bool,
    },
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Cue {
    pub tick: u32,
    pub fragment: usize,
    #[serde(flatten)]
    pub assignment: Assignment,
}

const HANGAR: &str = "trap_037_airsup";

// 空援的 SourceSelector 按 trap_airsup_base 选择场上实例。卡片、相同别名或
// 只经模板替换得到的名称不足以证明实例持有该效果。
fn hangar_cell(p: &Preset, stage: &super::Stage) -> Result<u16> {
    let inst = &p.raw["inst"];
    ensure!(
        p.id == HANGAR
            && inst["characterKey"] == HANGAR
            && [p.id.as_str(), p.key()].into_iter().all(|key| stage
                .rules
                .replace
                .get(key)
                .is_none_or(|id| id == key)),
        "hangar_replacement_unverified"
    );
    ensure!(
        p.skill_id.as_deref() == Some("sktok_airsup")
            && p.skill_index == 0
            && p.main_skill_lvl == 1
            && p.gaps.is_empty()
            && inst["level"] == 1
            && inst["phase"] == 0
            && [
                "overrideTalents",
                "overrideSkillBlackboard",
                "masterInfos",
                "uniEquipIds"
            ]
            .iter()
            .all(|&key| p.raw[key].is_null() || p.raw[key].as_array().is_some_and(Vec::is_empty)),
        "unsupported_hangar_configuration"
    );
    let pos = p.position.context("missing_hangar_position")?;
    stage
        .board
        .cell(pos.row, pos.col)
        .context("hangar_cell_out_of_bounds")
}

pub(super) fn cues(stage: &mut super::Stage, preset: &Presets<'_>) -> Result<()> {
    let mut scripts = BTreeMap::new();
    for p in preset
        .character_insts
        .iter()
        .chain(&preset.character_cards)
        .filter(|p| p.scheduled || (!p.hidden && p.position.is_some()))
    {
        let op = stage
            .ops
            .iter()
            .position(|op| op.predefined_key.as_deref() == Some(p.key()))
            .with_context(|| format!("unsupported_predefined_operator:{}", p.id))?;
        let assignment = if p.position.is_some() {
            let pick = placement(p, op, &stage.board)?;
            if p.scheduled {
                stage.reserved.insert(op);
            }
            Assignment::Place {
                op,
                cell: pick.cell,
                dir: pick.dir,
            }
        } else {
            stage.locked_cards.insert(op);
            Assignment::Unlock { op }
        };
        ensure!(
            scripts.insert(p.key(), (p.scheduled, assignment)).is_none(),
            "ambiguous_predefined_key:{}",
            p.key()
        );
    }
    for p in &preset.token_insts {
        if p.id != HANGAR && p.raw["inst"]["characterKey"] != HANGAR {
            continue;
        }
        let cell = match hangar_cell(p, stage) {
            Ok(cell) => cell,
            Err(reason) => {
                stage.warnings.insert(format!("device:{HANGAR}:{reason}"));
                continue;
            }
        };
        // Presets::read 已结算难度对应的 level_predefines_enable。
        if !p.hidden && !stage.hangars.insert(cell) {
            stage
                .warnings
                .insert(format!("device:{HANGAR}:overlapping_hangars"));
        }
        if preset
            .token_insts
            .iter()
            .chain(&preset.token_cards)
            .chain(&preset.character_insts)
            .chain(&preset.character_cards)
            .filter(|other| other.key() == p.key())
            .count()
            != 1
        {
            scripts.remove(p.key());
            stage.warnings.insert(format!(
                "device:{HANGAR}:ambiguous_hangar_alias:{}",
                p.key()
            ));
            continue;
        }
        scripts.insert(
            p.key(),
            (p.hidden, Assignment::Hangar { cell, active: true }),
        );
    }
    let mut live = stage.hangars.clone();
    let mut pending_unlocks = preset
        .input_cards_deleted
        .then(|| stage.locked_cards.clone());
    for w in &mut stage.waves {
        for (action, a) in w.actions.iter().enumerate() {
            if a.kind == 9 {
                let tick = a.trigger_tick.context("missing_battle_event_time")?;
                w.cues.push(Cue {
                    tick,
                    fragment: a.fragment,
                    assignment: Assignment::BattleEvent { action },
                });
                continue;
            }
            if !matches!(a.kind, 6 | 8 | 10) {
                continue;
            }
            if matches!(a.kind, 6 | 10)
                && a.count == 1
                && let Some(key) = a.script_key.as_deref()
                && (stage.rules.obstacle_presets.contains_key(key)
                    || stage
                        .rules
                        .crate_card
                        .as_ref()
                        .is_some_and(|p| p.key == key))
            {
                w.cues.push(Cue {
                    tick: a.trigger_tick.context("missing_obstacle_trigger_time")?,
                    fragment: a.fragment,
                    assignment: Assignment::Obstacle {
                        action,
                        active: a.kind == 6,
                    },
                });
                continue;
            }
            let Some(&(hidden, assignment)) = a.script_key.as_deref().and_then(|k| scripts.get(k))
            else {
                ensure!(!preset.input_cards_deleted, "unbound_input_card_action");
                if a.script_key
                    .as_deref()
                    .is_some_and(|key| key.split('#').next() == Some(HANGAR))
                {
                    stage
                        .warnings
                        .insert(format!("device:{HANGAR}:unbound_hangar_action"));
                }
                stage
                    .warnings
                    .insert("scripted_devices_not_simulated".into());
                continue;
            };
            if let Some(pending) = &mut pending_unlocks {
                ensure!(
                    matches!((a.kind, assignment), (6, Assignment::Unlock { op }) if pending.remove(&op)),
                    "invalid_input_card_unlock"
                );
            }
            let assignment = match (a.kind, hidden, assignment) {
                (6 | 10, _, Assignment::Hangar { cell, .. }) => {
                    if a.kind == 10 || stage.board.tiles[usize::from(cell)].deploy != 0 {
                        stage.warnings.insert(format!(
                            "device:{HANGAR}:hangar_occupancy_change_unverified"
                        ));
                    }
                    Assignment::Hangar {
                        cell,
                        active: a.kind == 6,
                    }
                }
                (_, _, Assignment::Hangar { .. }) => {
                    stage.warnings.insert(format!(
                        "device:{HANGAR}:unsupported_hangar_action:{}:{}",
                        a.kind, a.count
                    ));
                    continue;
                }
                (6, true, v) => v,
                (10, _, Assignment::Place { op, cell, .. }) => Assignment::Withdraw { op, cell },
                _ => {
                    stage
                        .warnings
                        .insert("scripted_preset_sequence_not_simulated".into());
                    continue;
                }
            };
            stage
                .warnings
                .insert("predefined_action_timing_unverified".into());
            let tick = a.trigger_tick.context("missing_predefined_trigger_tick")?;
            w.cues.push(Cue {
                tick,
                fragment: a.fragment,
                assignment,
            });
        }
        w.cues.sort_by_key(|c| {
            (
                c.fragment,
                matches!(c.assignment, Assignment::WaitFragment { .. }),
                c.tick,
            )
        });
        w.cues.retain(|cue| {
            let Assignment::Hangar { cell, active } = cue.assignment else {
                return true;
            };
            let changed = if active {
                live.insert(cell)
            } else {
                live.remove(&cell)
            };
            if !changed {
                stage
                    .warnings
                    .insert(format!("device:{HANGAR}:ambiguous_hangar_sequence"));
            }
            changed
        });
    }
    ensure!(
        pending_unlocks.is_none_or(|pending| pending.is_empty()),
        "missing_input_card_unlock"
    );
    Ok(())
}
