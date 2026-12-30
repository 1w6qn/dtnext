use super::{Board, Node, Timing, Track, TrackEnd, frames};
use crate::map::{CARDINAL, HIDDEN, Point};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Record;
use dtnext_plan_stream::Budget;
use std::collections::BTreeSet;

const MAX_TRACK: usize = 4096;

// 放箱检查含未抽中的路线。只验最后一次传送落点（无传送则用出生点）到终点的连通性。
pub(super) fn ground_routes(
    board: &Board,
    row: Record<'_>,
    warnings: &mut BTreeSet<String>,
) -> Vec<(u16, u16)> {
    let mut routes = BTreeSet::new();
    for field in ["Routes", "ExtraRoutes"] {
        for (i, route) in row.record_positions(field) {
            if route.i64("MotionMode") != Some(0) {
                continue;
            }
            let start = route
                .records("Checkpoints")
                .filter(|p| p.i64("Type") == Some(6))
                .last()
                .map_or_else(
                    || board.pos(route, "StartPosition"),
                    |p| board.pos(p, "Position"),
                );
            match (start, board.pos(route, "EndPosition")) {
                (Ok(start), Ok(end)) => {
                    routes.insert((start, end));
                }
                _ => {
                    warnings.insert(format!("unresolved_ground_route:{field}:{i}"));
                }
            }
        }
    }
    routes.into_iter().collect()
}

fn offset(rec: Record<'_>, key: &str) -> Result<Point> {
    let Some(v) = rec.table(key) else {
        return Ok(Point::default());
    };
    let p = Point {
        row: v.f32("Y").unwrap_or_default(),
        col: v.f32("X").unwrap_or_default(),
    };
    ensure!(
        p.row.is_finite() && p.col.is_finite(),
        "invalid_route_offset:{key}"
    );
    Ok(p)
}

struct Geometry<'a> {
    board: &'a Board,
    budget: &'a Budget,
}

impl Geometry<'_> {
    fn append(
        &self,
        track: &mut Track,
        to: u16,
        goal: Point,
        reach: f32,
        keep_command: bool,
    ) -> Result<()> {
        let smooth_reach = track.smooth_reach;
        let nodes = &mut track.nodes;
        let origin = nodes.last().unwrap();
        let from = origin.cell;
        ensure!(from != HIDDEN && to != HIDDEN, "movement_while_hidden");
        let Some(mut path) = self.board.path(
            from,
            to,
            track.air,
            track.diag,
            track.every_tile,
            self.budget,
        )?
        else {
            // 保留这条指令的目标，供仇恨计算和地图变化后重新寻路。不能把断路当成到达。
            let guide = nodes.len();
            return track.push_command(Node {
                cell: to,
                destination: goal,
                reach: reach.max(0.05),
                guide,
                after: Timing::Unreachable,
                remaining: 0,
            });
        };
        if path.is_empty() {
            if !keep_command && origin.destination == goal {
                return Ok(());
            }
            path.push(to);
        }
        for turn in path {
            let origin = nodes.last().unwrap().destination;
            let destination = if turn == to {
                goal
            } else {
                self.board.center(turn)
            };
            let delta = (destination.row - origin.row)
                .abs()
                .max((destination.col - origin.col).abs());
            let steps = (delta.round() as usize).max(1);
            ensure!(
                steps <= MAX_TRACK.saturating_sub(nodes.len()),
                "route_too_large"
            );
            let guide = nodes.len() + steps - 1;
            // 保留沿途格供规划和定位使用。移动始终指向平滑后的转折点。
            for step in 1..=steps {
                let (cell, point) = if step == steps {
                    (turn, destination)
                } else {
                    let point = origin.towards(destination, step as f32 / steps as f32);
                    (
                        point
                            .cell(self.board)
                            .context("route_sample_out_of_bounds")?,
                        point,
                    )
                };
                let length = point.distance2(nodes.last().unwrap().destination).sqrt();
                nodes.push(Node {
                    cell,
                    destination: point,
                    reach: if step == steps && turn == to {
                        reach.max(0.05)
                    } else if smooth_reach {
                        0.25
                    } else {
                        0.05
                    },
                    guide,
                    after: Timing::Travel((length * CARDINAL as f32).round() as u32),
                    remaining: 0,
                });
            }
        }

        track.anchors.push(nodes.len() - 1);
        Ok(())
    }

    fn replay(&self, track: &mut Track, node: Node) -> Result<()> {
        if matches!(node.after, Timing::Travel(_) | Timing::Unreachable) {
            self.append(track, node.cell, node.destination, node.reach, true)
        } else {
            track.push_command(node)
        }
    }
}

impl Track {
    pub(super) fn load(
        board: &Board,
        route: Record<'_>,
        hold_stationary: bool,
        rooted: bool,
        warnings: &mut BTreeSet<String>,
        budget: &Budget,
    ) -> Result<Track> {
        let mode = route.i64("MotionMode").unwrap_or_default();
        ensure!(matches!(mode, 0 | 1), "invalid_motion");
        let air = mode == 1;
        let every_tile = route.bool("VisitEveryTileCenter").unwrap_or_default();
        let diag = route.bool("AllowDiagonalMove").unwrap_or_default() && !every_tile;
        let visit_centers = every_tile || route.bool("VisitEveryNodeCenter").unwrap_or_default();
        let stable = route.list("Checkpoints").is_none_or(|p| p.len() == 0);
        warnings.insert("waypoint_arrival_radius_unverified".into());
        if diag {
            warnings.insert("diagonal_path_selection_unverified".into());
        }
        let start = board.pos(route, "StartPosition")?;
        let origin = board
            .center(start)
            .translated(offset(route, "SpawnOffset")?);
        let random_range = offset(route, "SpawnRandomRange")?;
        let geometry = Geometry { board, budget };
        let mut track = Track {
            air,
            diag,
            every_tile,
            random_range,
            smooth_reach: stable && !visit_centers,
            end: TrackEnd::Exit,
            anchors: Vec::new(),
            nodes: vec![Node {
                cell: start,
                destination: origin,
                reach: 0.,
                guide: 0,
                after: Timing::Jump,
                remaining: 0,
            }],
        };
        let mut at = start;
        let mut patrol = Vec::new();
        let mut mixed = false;
        let mut checkpoints = route.records("Checkpoints").peekable();
        let mut previous_move = None;
        while let Some(p) = checkpoints.next() {
            if budget.should_stop() {
                bail!("interrupted")
            }
            let kind = p.i64("Type").unwrap_or_default();
            let shift = offset(p, "ReachOffset")?;
            if p.bool("RandomizeReachOffset").unwrap_or_default() {
                warnings.insert("checkpoint_random_offset_not_simulated".into());
            }
            let reach = p.f32("ReachDistance").unwrap_or_default();
            ensure!(reach.is_finite(), "invalid_reach_distance");
            let n = frames(p.f32("Time").unwrap_or_default())?;
            mixed |= kind != 8 && !patrol.is_empty();
            match kind {
                0 | 8 => {
                    let next = board.pos(p, "Position")?;
                    let fixed = kind == 0
                        && !p.bool("RandomizeReachOffset").unwrap_or_default()
                        && reach == 0.;
                    if at == HIDDEN
                        && fixed
                        && previous_move == Some((next, shift))
                        && checkpoints.peek().is_some_and(|r| r.i64("Type") == Some(6))
                    {
                        warnings.insert("hidden_repeated_waypoint_timing_unverified".into());
                        continue;
                    }
                    ensure!(at != HIDDEN, "movement_while_hidden");
                    previous_move = fixed.then_some((next, shift));
                    geometry.append(
                        &mut track,
                        next,
                        board.center(next).translated(shift),
                        reach.max(0.),
                        false,
                    )?;
                    at = next;
                    if kind == 8 {
                        patrol.push((at, shift, reach.max(0.), track.nodes.len() - 1));
                    }
                }
                1..=4 => {
                    let after = match kind {
                        1 => Timing::Wait(n),
                        2 => Timing::Play(n),
                        3 => Timing::Fragment(n),
                        _ => Timing::Wave(n),
                    };
                    track.push_command(Node {
                        cell: at,
                        destination: track.nodes.last().unwrap().destination,
                        reach: 0.,
                        guide: 0,
                        after,
                        remaining: 0,
                    })?;
                }
                5 | 6 => {
                    if kind == 6 {
                        previous_move = None;
                    }
                    at = if kind == 5 {
                        HIDDEN
                    } else {
                        board.pos(p, "Position")?
                    };
                    track.push_command(Node {
                        cell: at,
                        destination: if at == HIDDEN {
                            track.nodes.last().unwrap().destination
                        } else {
                            board.center(at).translated(shift)
                        },
                        reach: 0.,
                        guide: 0,
                        after: Timing::Jump,
                        remaining: 0,
                    })?;
                }
                _ => bail!("dynamic_checkpoint"),
            }
        }
        let end = if at == HIDDEN {
            // 地面敌人在进入地穴格时坠落。末尾 DISAPPEAR 仅改变可见性，不再补走到中心。
            let end = board.pos(route, "EndPosition")?;
            ensure!(
                !air
                    && !rooted
                    && !hold_stationary
                    && patrol.is_empty()
                    && board.tiles[usize::from(end)].hole
                    && previous_move.is_some_and(|(cell, _)| cell == end)
                    && matches!(track.nodes.as_slice(), [.., last, hide]
                        if last.cell == end
                            && matches!(last.after, Timing::Travel(_))
                            && last.destination.cell(board) == Some(end)
                            && hide.after == Timing::Jump),
                "unpaired_teleport"
            );
            warnings.insert("hidden_exit_timing_unverified".into());
            TrackEnd::Exit
        } else if rooted
            && route
                .records("Checkpoints")
                .all(|p| matches!(p.i64("Type"), Some(1..=4)))
            && board.pos(route, "EndPosition")? != start
        {
            // 自缚单位的占位终点可能和出生点不连通，保留原地发生的等待与激活。
            TrackEnd::Hold
        } else if let Some(&(first, shift, reach, mut restart)) = patrol.first() {
            warnings.insert("patrol_target_priority_unverified".into());
            if mixed {
                // 首轮完成一次性指令，后续只重复 PATROL_MOVE 节点。
                warnings.insert("patrol_interleaved_commands_unverified".into());
                geometry.append(
                    &mut track,
                    first,
                    board.center(first).translated(shift),
                    reach,
                    false,
                )?;
                restart = track.nodes.len() - 1;
                for &(cell, delta, radius, _) in patrol.iter().skip(1) {
                    geometry.append(
                        &mut track,
                        cell,
                        board.center(cell).translated(delta),
                        radius,
                        false,
                    )?;
                }
            }
            geometry.append(
                &mut track,
                first,
                board.center(first).translated(shift),
                reach,
                false,
            )?;
            TrackEnd::Patrol { restart }
        } else {
            let end = board.pos(route, "EndPosition")?;
            geometry.append(&mut track, end, board.center(end), 0., false)?;
            if track.nodes.len() == 1 && hold_stationary {
                TrackEnd::Hold
            } else {
                ensure!(track.nodes.len() > 1, "empty_route");
                TrackEnd::Exit
            }
        };
        track.end = end;
        track.measure();
        let mut has_unreachable = false;
        for &i in &track.anchors {
            if track.nodes[i].after != Timing::Unreachable {
                continue;
            }
            has_unreachable = true;
            let from = track.nodes[i - 1].cell;
            let to = track.nodes[i].cell;
            let passable = |cell: u16| {
                let tile = &board.tiles[usize::from(cell)];
                if air { tile.fly } else { tile.walk }
            };
            let (cause, evidence) = if !passable(from) {
                ("impassable_origin", "avoidance_not_simulated")
            } else if !passable(to) {
                ("impassable_target", "stop_and_recovery_unverified")
            } else {
                ("disconnected", "stop_and_recovery_unverified")
            };
            let (r, c) = board.rc(from);
            let (rr, cc) = board.rc(to);
            warnings.insert(format!(
                "unreachable_waypoint:{cause}:{r},{c}->{rr},{cc}:{evidence}"
            ));
        }
        if !has_unreachable && track.nodes[0].remaining == 0 && end == TrackEnd::Exit {
            warnings.insert("stationary_exit_timing_unverified".into());
        }
        Ok(track)
    }

    fn push_command(&mut self, node: Node) -> Result<()> {
        ensure!(self.nodes.len() < MAX_TRACK, "route_too_large");
        self.anchors.push(self.nodes.len());
        self.nodes.push(node);
        Ok(())
    }

    fn measure(&mut self) {
        let nodes = &mut self.nodes;
        nodes.last_mut().unwrap().remaining = 0;
        let mut remaining = 0u32;
        for i in (1..nodes.len()).rev() {
            if let Timing::Travel(_) = nodes[i].after {
                let a = nodes[i].destination;
                let b = nodes[i - 1].destination;
                let distance = (a.row - b.row).abs() + (a.col - b.col).abs();
                remaining = remaining.saturating_add((distance * CARDINAL as f32).round() as u32);
            }
            nodes[i - 1].remaining = remaining;
        }
    }

    pub(crate) fn rerouted(
        &self,
        board: &Board,
        cursor: Option<(usize, Point)>,
        budget: &Budget,
    ) -> Result<Self> {
        let geometry = Geometry { board, budget };
        let node = cursor.map_or(0, |(i, _)| i);
        let mut origin = self.nodes[node];
        origin.after = Timing::Jump;
        origin.guide = 0;
        origin.reach = 0.;
        if let Some((_, position)) = cursor
            && self
                .nodes
                .get(node + 1)
                .is_some_and(|n| matches!(n.after, Timing::Travel(_) | Timing::Unreachable))
        {
            // 出生偏移可能伸出地图；此时仍使用原本的出生格寻路。
            if let Some(cell) = position
                .cell(board)
                .filter(|&i| board.tiles[usize::from(i)].walk)
            {
                origin.cell = cell;
            }
            origin.destination = position;
        }
        let mut track = Track {
            end: self.end,
            air: self.air,
            diag: self.diag,
            every_tile: self.every_tile,
            smooth_reach: self.smooth_reach,
            random_range: self.random_range,
            nodes: vec![origin],
            anchors: Vec::new(),
        };
        let next = self.anchors.partition_point(|&i| i <= node);
        let future = &self.anchors[next..];
        for &i in future {
            geometry.replay(&mut track, self.nodes[i])?;
        }
        if let TrackEnd::Patrol { restart } = self.end {
            let restart = if restart > node {
                let at = future
                    .binary_search(&restart)
                    .ok()
                    .context("missing_patrol_anchor")?;
                track.anchors[at]
            } else if cursor.is_some()
                && let Some(&pivot) = future.first()
            {
                // 目标已经进入巡逻环。从下一个巡逻点接回整圈，不把改道时的位置变成巡逻点。
                let first = track.anchors[0];
                for &i in self.anchors.iter().filter(|&&i| i > restart && i <= pivot) {
                    geometry.replay(&mut track, self.nodes[i])?;
                }
                first
            } else {
                0
            };
            track.end = TrackEnd::Patrol { restart };
        }
        track.measure();
        Ok(track)
    }
}
