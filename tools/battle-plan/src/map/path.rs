use super::{Board, Cell, HIDDEN, Mask, OBSTACLE_COST};
use anyhow::{Result, bail, ensure};
use dtnext_plan_stream::Budget;
use std::collections::VecDeque;

impl Board {
    // 寻路允许高代价穿过可破坏障碍，放箱则要单独确认之前能绕开的路仍然可通行。
    pub(crate) fn check_box_path(
        &self,
        start: Cell,
        end: Cell,
        added: Cell,
        budget: &Budget,
    ) -> Result<()> {
        let reachable = |before: bool| -> Result<bool> {
            let clear = |cell: Cell| {
                let tile = &self.tiles[usize::from(cell)];
                tile.walk && !tile.hole && (!tile.obstacle || before && cell == added)
            };
            if !clear(start) || !clear(end) {
                return Ok(false);
            }
            let mut seen = Mask::default();
            seen.add(end);
            let mut queue = VecDeque::from([end]);
            while let Some(p) = queue.pop_front() {
                if p == start {
                    return Ok(true);
                }
                if budget.should_stop() {
                    bail!("interrupted")
                }
                for q in self.neighbors(p) {
                    if !seen.has(q) && clear(q) && self.allowed(p, q, false) {
                        seen.add(q);
                        queue.push_back(q);
                    }
                }
            }
            Ok(false)
        };
        ensure!(
            reachable(false)? || !reachable(true)?,
            "box_blocks_route:{added}:{start}:{end}"
        );
        Ok(())
    }

    fn neighbors(&self, p: Cell) -> impl Iterator<Item = Cell> + '_ {
        let (r, c) = self.rc(p);
        [(1, 0), (0, 1), (-1, 0), (0, -1)]
            .into_iter()
            .filter_map(move |(dr, dc)| self.cell(r + dr, c + dc))
    }

    fn move_cost(&self, cell: Cell, air: bool) -> u64 {
        let tile = &self.tiles[cell as usize];
        if air {
            1
        } else if tile.hole {
            1_000_000
        } else if tile.obstacle {
            OBSTACLE_COST
        } else {
            1
        }
    }

    pub(crate) fn path(
        &self,
        start: Cell,
        end: Cell,
        air: bool,
        diagonal: bool,
        every_tile: bool,
        budget: &Budget,
    ) -> Result<Option<Vec<Cell>>> {
        if start == end {
            return Ok(Some(Vec::new()));
        }
        if !self.allowed(end, end, air) || !self.allowed(start, start, air) {
            return Ok(None);
        }
        let mut cost = vec![u64::MAX; self.tiles.len()];
        let mut next = vec![HIDDEN; self.tiles.len()];
        let mut queued = vec![false; self.tiles.len()];
        cost[end as usize] = 0;
        queued[end as usize] = true;
        let mut queue = VecDeque::from([end]);
        // 从目的地逆推四邻域，严格更小时才换路。同代价格由入队次序决定。
        while let Some(p) = queue.pop_front() {
            if budget.should_stop() {
                bail!("interrupted")
            }
            queued[p as usize] = false;
            for q in self.neighbors(p) {
                if !self.allowed(p, q, air) {
                    continue;
                }
                let value = cost[p as usize] + self.move_cost(q, air);
                let i = q as usize;
                if value < cost[i] {
                    next[i] = p;
                    cost[i] = value;
                    if !queued[i] {
                        queued[i] = true;
                        queue.push_back(q);
                    }
                }
            }
        }
        if next[start as usize] == HIDDEN {
            return Ok(None);
        }
        let mut route = Vec::new();
        let mut p = start;
        while p != end {
            route.push(p);
            p = next[p as usize];
        }
        if !every_tile {
            // 平滑会复用已处理格的后继。只需依次处理这条链上可达的格子。
            route.sort_unstable();
            for &p in &route {
                let mut q = next[p as usize];
                while q != end {
                    let candidate = next[q as usize];
                    if diagonal {
                        if !self.clear_segment(p, candidate, air) {
                            break;
                        }
                    } else {
                        let (r, c) = self.rc(p);
                        let (rr, cc) = self.rc(candidate);
                        if r != rr && c != cc {
                            break;
                        }
                    }
                    q = candidate;
                }
                next[p as usize] = q;
            }
        }
        route.clear();
        let mut p = start;
        while p != end {
            p = next[p as usize];
            route.push(p);
        }
        Ok(Some(route))
    }

    fn clear_segment(&self, from: Cell, to: Cell, air: bool) -> bool {
        let (ra, ca) = self.rc(from);
        let (rb, cb) = self.rc(to);
        let steep = (rb - ra).abs() > (cb - ca).abs();
        let (mut a, mut b) = if steep {
            ((ra, ca), (rb, cb))
        } else {
            ((ca, ra), (cb, rb))
        };
        if a.0 > b.0 {
            std::mem::swap(&mut a, &mut b);
        }
        let dx = b.0 - a.0;
        let dy = (b.1 - a.1).abs();
        let sign = (b.1 - a.1).signum();
        let cell = |x: i16, y: i16| {
            let (r, c) = if steep { (x, y) } else { (y, x) };
            r as Cell * self.cols + c as Cell
        };
        let clear = |p| self.allowed(p, p, air) && self.move_cost(p, air) < OBSTACLE_COST;
        // 短轴仅跨一格时整条两格宽通道都必须可通行。
        if dy == 1 && (a.0..=b.0).any(|x| !clear(cell(x, a.1)) || !clear(cell(x, b.1))) {
            return false;
        }
        let mut y = a.1;
        let mut error = -dx;
        for x in a.0..b.0 {
            let p = cell(x, y);
            let straight = cell(x + 1, y);
            if !clear(p) || !clear(straight) || !self.allowed(p, straight, air) {
                return false;
            }
            error += 2 * dy;
            if error >= 0 {
                let across = cell(x, y + sign);
                let target = cell(x + 1, y + sign);
                if !clear(across)
                    || !clear(target)
                    || !self.allowed(p, across, air)
                    || !self.allowed(across, target, air)
                    || !self.allowed(straight, target, air)
                {
                    return false;
                }
                error -= 2 * dx;
                y += sign;
            }
        }
        true
    }
}
