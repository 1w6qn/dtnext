use super::{Board, Node, Timing, Track, frames};
use crate::map::HIDDEN;
use anyhow::{Result, bail, ensure};
use dtnext_data::Record;
use dtnext_plan_stream::Budget;
use std::collections::BTreeSet;

const MAX_TRACK: usize = 4096;

fn nonzero_vector(rec: Record<'_>, key: &str) -> bool {
    rec.table(key).is_some_and(|v| {
        ["X", "Y"]
            .into_iter()
            .any(|k| v.f32(k).unwrap_or_default().abs() > f32::EPSILON)
    })
}

impl Track {
    pub(super) fn load(
        board: &Board,
        route: Record<'_>,
        warnings: &mut BTreeSet<String>,
        budget: &Budget,
    ) -> Result<Track> {
        let mode = route.i64("MotionMode").unwrap_or_default();
        ensure!(matches!(mode, 0 | 1), "invalid_motion");
        let air = mode == 1;
        let diag = route.bool("AllowDiagonalMove").unwrap_or_default()
            && !route.bool("VisitEveryTileCenter").unwrap_or_default();
        if route.bool("VisitEveryCheckPoint").unwrap_or(false)
            || route.bool("VisitEveryNodeCenter").unwrap_or(false)
        {
            warnings.insert("checkpoint_arrival_quantized".into());
        }
        let start = board.pos(route, "StartPosition")?;
        let end = board.pos(route, "EndPosition")?;
        let mut nodes = vec![Node {
            cell: start,
            after: Timing::Jump,
            remaining: 0,
        }];
        let mut at = start;
        if nonzero_vector(route, "SpawnOffset") || nonzero_vector(route, "SpawnRandomRange") {
            warnings.insert("spawn_offsets_centered".into());
        }
        let append = |nodes: &mut Vec<Node>, from, to| {
            for (cell, d) in board.path(from, to, air, diag, budget)? {
                nodes.push(Node {
                    cell,
                    after: Timing::Travel(d),
                    remaining: 0,
                });
            }
            Ok::<_, anyhow::Error>(())
        };
        for p in route.records("Checkpoints") {
            if budget.should_stop() {
                bail!("interrupted")
            }
            let kind = p.i64("Type").unwrap_or_default();
            if nonzero_vector(p, "ReachOffset") || p.f32("ReachDistance").unwrap_or_default() != 0.
            {
                warnings.insert("checkpoint_offsets_centered".into());
            }
            let n = frames(p.f32("Time").unwrap_or_default())?;
            match kind {
                0 => {
                    let next = board.pos(p, "Position")?;
                    ensure!(at != HIDDEN, "movement_while_hidden");
                    append(&mut nodes, at, next)?;
                    at = next;
                }
                1..=4 => {
                    let after = match kind {
                        1 => Timing::Wait(n),
                        2 => Timing::Play(n),
                        3 => Timing::Fragment(n),
                        _ => Timing::Wave(n),
                    };
                    nodes.push(Node {
                        cell: at,
                        after,
                        remaining: 0,
                    });
                }
                5 | 6 => {
                    at = if kind == 5 {
                        HIDDEN
                    } else {
                        board.pos(p, "Position")?
                    };
                    nodes.push(Node {
                        cell: at,
                        after: Timing::Jump,
                        remaining: 0,
                    });
                }
                _ => bail!("dynamic_checkpoint"),
            }
            ensure!(nodes.len() <= MAX_TRACK, "route_too_large");
        }
        ensure!(at != HIDDEN, "unpaired_teleport");
        append(&mut nodes, at, end)?;
        ensure!(
            nodes.len() > 1 && nodes.len() <= MAX_TRACK,
            "empty_or_excessive_route"
        );
        let mut remaining = 0;
        for n in nodes.iter_mut().rev() {
            n.remaining = remaining;
            if let Timing::Travel(d) = n.after {
                remaining += d
            }
        }
        ensure!(remaining > 0, "stationary_target");
        Ok(Track { air, nodes })
    }
}
