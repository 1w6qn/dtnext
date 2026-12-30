use super::{Stage, Target, World};
use crate::{
    map::{Board, Point},
    stage::{Timing, Track, TrackEnd},
};
use anyhow::{Result, ensure};
use dtnext_plan_stream::Budget;
use std::sync::Arc;

fn same_path(a: &Track, b: &Track) -> bool {
    std::ptr::eq(a, b) || a.end == b.end && a.anchors == b.anchors && a.nodes == b.nodes
}

// 从格子内重新采样可能改变中间节点。转向点和指令都没变时沿用正在走的那一段。
fn turns(track: &Track, node: usize) -> impl Iterator<Item = (u16, Point, f32, Timing)> + '_ {
    track
        .nodes
        .iter()
        .enumerate()
        .skip(node + 1)
        .filter_map(|(i, n)| {
            let command = match n.after {
                Timing::Travel(_) if i != n.guide => return None,
                Timing::Travel(_) => Timing::Travel(0),
                other => other,
            };
            Some((n.cell, n.destination, n.reach, command))
        })
}

impl World {
    pub(super) fn spawn_detour(&self, track: usize) -> Option<Arc<Track>> {
        self.detours.get(track).and_then(Clone::clone)
    }

    pub(super) fn repath(
        &mut self,
        s: &Stage,
        board: &Board,
        added_box: Option<u16>,
        b: &Budget,
    ) -> Result<()> {
        if let Some(cell) = added_box {
            ensure!(
                board
                    .tiles
                    .get(usize::from(cell))
                    .is_some_and(|t| t.obstacle),
                "missing_added_box"
            );
            for &(start, end) in &s.ground_routes {
                board.check_box_path(start, end, cell, b)?;
            }
        }
        let mut detours = Vec::with_capacity(s.tracks.len());
        for (index, original) in s.tracks.iter().enumerate() {
            ensure!(!b.should_stop(), "interrupted");
            if original.air || original.anchors.is_empty() {
                detours.push(None);
                continue;
            }
            let next = original.rerouted(board, None, b)?;
            let route = if same_path(original, &next) {
                None
            } else if let Some(Some(old)) = self.detours.get(index)
                && same_path(old, &next)
            {
                Some(Arc::clone(old))
            } else {
                Some(Arc::new(next))
            };
            detours.push(route);
        }

        let mut updates = Vec::new();
        for (i, e) in self.active.iter().enumerate() {
            ensure!(!b.should_stop(), "interrupted");
            let old = e.track(s);
            if e.hp <= 0
                || e.air(s)
                || e.stationary_summon()
                || s.enemies[e.spawn.enemy].rooted
                || e.node + 1 >= old.nodes.len()
            {
                continue;
            }
            let index = e.spawn.track;
            let original = &s.tracks[index];
            let previous = self
                .detours
                .get(index)
                .and_then(Option::as_deref)
                .unwrap_or(original);
            let replacement = detours[index].as_deref().unwrap_or(original);
            if same_path(old, previous) {
                if same_path(old, replacement) {
                    continue;
                }
                if e.pending_born.is_some() || e.node == 0 && e.position == old.nodes[0].destination
                {
                    updates.push((i, detours[index].clone()));
                    continue;
                }
            }
            let next = old.rerouted(board, Some((e.node, e.position)), b)?;
            if old.end == next.end && turns(old, e.node).eq(turns(&next, 0)) {
                continue;
            }
            updates.push((i, Some(Arc::new(next))));
        }
        // 所有路径都成功后再提交。当前坐标、速度、阻挡和绝对等待截止帧均不重置。
        ensure!(!b.should_stop(), "interrupted");
        self.detours = detours;
        for (i, route) in updates {
            let target = &mut self.active[i];
            let stalled = target.track(s).nodes[target.node + 1].after == Timing::Unreachable;
            target.node = 0;
            target.detour = route;
            match target.track(s).nodes.get(1).map(|n| n.after) {
                Some(Timing::Unreachable) => {
                    target.velocity = Point::default();
                    target.movement = u32::MAX;
                }
                Some(Timing::Travel(_)) if stalled && target.movement == u32::MAX => {
                    target.movement = target.next(s, self.tick.max(target.ready));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Target {
    pub(super) fn track<'a>(&'a self, s: &'a Stage) -> &'a Track {
        self.detour
            .as_deref()
            .unwrap_or(&s.tracks[self.spawn.track])
    }

    pub(super) fn stamp_detour(&self, mut push: impl FnMut(u64)) {
        let Some(track) = &self.detour else { return };
        let end = match track.end {
            TrackEnd::Exit => 0,
            TrackEnd::Hold => 1,
            TrackEnd::Patrol { restart } => 2 + restart as u64,
        };
        push((track.nodes.len() as u64) << 32 | end);
        push(track.anchors.len() as u64);
        for &anchor in &track.anchors {
            push(anchor as u64);
        }
        for node in &track.nodes {
            let (action, value) = match node.after {
                Timing::Travel(n) => (0u64, n),
                Timing::Wait(n) => (1, n),
                Timing::Play(n) => (2, n),
                Timing::Wave(n) => (3, n),
                Timing::Fragment(n) => (4, n),
                Timing::Jump => (5, 0),
                Timing::Unreachable => (6, 0),
            };
            push((u64::from(node.cell) << 48) | ((node.guide as u64) << 32) | u64::from(value));
            push((action << 32) | u64::from(node.reach.to_bits()));
            push(
                (u64::from(node.destination.row.to_bits()) << 32)
                    | u64::from(node.destination.col.to_bits()),
            );
        }
    }
}
