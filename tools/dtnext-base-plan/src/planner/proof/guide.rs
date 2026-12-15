//! 先生成完整跨班可行解，作为分支定界的下界。速度只改变试算顺序，不能证明支配。
use super::*;

type Line = Vec<Vec<Action>>;

pub(super) struct Guide {
    lines: VecDeque<Line>,
    first: Option<(Vec<Action>, Node)>,
    pub(super) projections: usize,
}

impl Frame {
    // 把启发式操作还原为本节点的座次与生产选择，再走同一枚举入口。
    // 即使前一班的换人改变了本班可选操作，也不会把树外方案当成证明下界。
    fn prefer(&mut self, pool: &[i64], actions: &[Action]) {
        let mut roster: Vec<_> = self.rooms.iter().map(|r| r.current.clone()).collect();
        let offset = roster.iter().map(Vec::len).sum::<usize>();
        for action in actions {
            if let Action::Assign(id, ids) = action {
                let Some(i) = self.rooms.iter().position(|r| &r.id == id) else {
                    continue;
                };
                let team: Vec<_> = ids
                    .iter()
                    .map(|id| pool.binary_search(id).unwrap_or(0))
                    .collect();
                for seat in roster.iter_mut().flatten() {
                    if team.contains(seat) {
                        *seat = 0;
                    }
                }
                for (seat, pick) in roster[i].iter_mut().zip(team) {
                    *seat = pick;
                }
            } else {
                let mut choice = action.clone();
                if let Action::Formula(_, _, count) = &mut choice {
                    *count = None;
                }
                for (i, row) in self.choices.iter().enumerate() {
                    if let Some(pos) = row.iter().position(|a| *a == choice) {
                        self.digits[offset + i] = pos + 1;
                    }
                }
            }
        }
        for ((digit, old), pick) in self
            .digits
            .iter_mut()
            .zip(self.rooms.iter().flat_map(|r| &r.current))
            .zip(roster.into_iter().flatten())
        {
            *digit = if pick == *old {
                0
            } else if pick == 0 {
                *old
            } else {
                pick
            };
        }
    }
}

fn speed(model: &Model<'_>, state: &mut PlayerState, kind: &str) -> i64 {
    model
        .rooms
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| {
            (state
                .get_f64(&["building", "rooms", &r.kind, &r.id, "buff", "speed"])
                .unwrap_or_default()
                * 10000.)
                .round() as i64
        })
        .sum()
}

impl Guide {
    pub(super) fn new(
        model: &Model<'_>,
        opening: &Node,
        seed: &Node,
        start: i64,
        count: usize,
    ) -> Result<Self> {
        let base = seed
            .steps
            .iter()
            .map(replay::start_actions)
            .collect::<Result<Line>>()?;
        let mut lines = VecDeque::from([base.clone()]);
        let mut sample = opening.state.fork();
        let mut projections = 0;
        if count <= 1 || model.apply_actions(&mut sample, &base[0], start)?.is_none() {
            return Ok(Self {
                lines,
                first: None,
                projections,
            });
        }
        let mut occupied = BTreeMap::new();
        let mut teams = BTreeMap::new();
        for room in model.rooms.iter().filter(|r| r.auto_assignment) {
            let mut team = room_ids(&mut sample, &room.id);
            team.resize(room.seats, -1);
            for (i, &id) in team.iter().enumerate().filter(|(_, id)| **id > 0) {
                occupied.insert(id, (room.id.clone(), i));
            }
            teams.insert(room.id.clone(), team);
        }
        let mut swaps = Vec::new();
        let initial = speed(model, &mut sample, "MANUFACTURE");
        let trade = speed(model, &mut sample, "TRADING");
        let mut special = BTreeSet::new();
        for r in model
            .rooms
            .iter()
            .filter(|r| r.auto_assignment && r.kind != "DORMITORY")
        {
            let team = &teams[&r.id];
            for &(id, skills) in model.shortlist.get(&r.kind).into_iter().flatten() {
                if skills == 0 || team.contains(&id) {
                    continue;
                }
                if r.kind == "TRADING" {
                    if let Some(op) = sample.get(&["troop", "chars", &id.to_string()]) {
                        let buffs = rules::building_skills::active_buffs(
                            model.package,
                            op["charId"].as_str().unwrap_or_default(),
                            level(&op),
                            op["evolvePhase"].as_i64().unwrap_or(0),
                            &r.kind,
                            false,
                        );
                        if buffs.iter().any(|b| {
                            ["trade_ord_long", "trade_ord_closure", "trade_ord_pepe"]
                                .iter()
                                .any(|prefix| b.buff_id.starts_with(prefix))
                        }) {
                            special.insert(id);
                        }
                    }
                }
                for (pos, &old) in team.iter().enumerate() {
                    let mut dest = team.clone();
                    dest[pos] = id;
                    let mut actions = vec![Action::Assign(r.id.clone(), dest)];
                    if let Some((source, j)) = occupied.get(&id) {
                        let mut other = teams[source].clone();
                        other[*j] = old;
                        actions.push(Action::Assign(source.clone(), other));
                    }
                    // 只在临时副本上测即时投影，实际心情交换、占位和订单由 evaluate 重算。
                    let mut state = sample.fork();
                    for action in &actions {
                        if let Action::Assign(slot, ids) = action {
                            state.set_value(
                                &["building", "roomSlots", slot, "charInstIds"],
                                json!(ids),
                            )?;
                        }
                    }
                    projections += 1;
                    if rules::recompute_char_scales_at(&mut state, Some(model.package), start)
                        .is_ok()
                    {
                        let production = speed(model, &mut state, "MANUFACTURE") - initial;
                        let trading = speed(model, &mut state, "TRADING") - trade;
                        swaps.push((
                            std::cmp::Reverse(production + trading),
                            std::cmp::Reverse(production),
                            r.id.clone(),
                            pos,
                            id,
                            actions,
                        ));
                    }
                }
            }
        }
        // 赤金紧张时，只看综合速度可能把制造增益抵消。两种排序分别合并不冲突的座位。
        for factory_first in [true, false] {
            if factory_first {
                swaps.sort_unstable_by(|a, b| a.1.cmp(&b.1).then_with(|| a.cmp(b)));
            } else {
                swaps.sort_unstable();
            }
            let mut joint = teams.clone();
            let mut seen = BTreeSet::new();
            for &(std::cmp::Reverse(total), std::cmp::Reverse(prod), ref room, pos, id, _) in &swaps
            {
                if (if factory_first { prod } else { total }) <= 0 {
                    break;
                }
                let old = teams[room][pos];
                if seen.contains(&id) || seen.contains(&old) || joint[room][pos] != old {
                    continue;
                }
                if let Some((src, j)) = occupied.get(&id) {
                    joint.get_mut(src).unwrap()[*j] = old;
                }
                joint.get_mut(room).unwrap()[pos] = id;
                seen.insert(id);
                if old > 0 {
                    seen.insert(old);
                }
                let mut line = base.clone();
                line[0].extend(
                    joint
                        .iter()
                        .filter(|(r, t)| teams[*r] != **t)
                        .map(|(r, t)| Action::Assign(r.clone(), t.clone())),
                );
                if !lines.contains(&line) {
                    lines.push_back(line);
                }
            }
        }
        // 固定收益和长单追加收益不会反映在即时速度中。
        let mut picks = BTreeSet::new();
        let mut premium = Vec::new();
        for (_, _, room, _, id, actions) in &swaps {
            if special.contains(id)
                && model
                    .rooms
                    .iter()
                    .any(|r| r.kind == "TRADING" && r.id == *room)
                && picks.insert((room.clone(), *id))
            {
                let mut line = base.clone();
                line[0].extend_from_slice(actions);
                premium.push(line.clone());
                lines.push_back(line);
            }
        }
        // 追加收益依赖实际能交多少单，同时尝试提高中枢与赤金生产效率。
        for (_, std::cmp::Reverse(prod), room, _, id, actions) in &swaps {
            if lines.len() >= count || premium.is_empty() {
                break;
            }
            if *prod <= 0 || !picks.insert((room.clone(), *id)) {
                continue;
            }
            for first in &premium {
                let mut line = first.clone();
                line[0].extend_from_slice(actions);
                lines.push_back(line);
            }
        }
        for (_, _, room, _, id, actions) in swaps {
            if lines.len() >= count {
                break;
            }
            if !picks.insert((room, id)) {
                continue;
            }
            let mut line = base.clone();
            line[0].extend(actions.clone());
            lines.push_back(line);
            if base.len() > 1 {
                let mut later = base.clone();
                let period = 1 + (picks.len() - 1) % (base.len() - 1);
                later[period].extend(actions);
                lines.push_back(later);
            }
        }
        lines.truncate(count);
        Ok(Self {
            lines,
            first: None,
            projections,
        })
    }

    pub(super) fn next(
        &mut self,
        model: &mut Model<'_>,
        opening: &Node,
        pool: &[i64],
        shifts: &[Shift],
        per_shift: &mut [usize],
    ) -> Result<Option<Node>> {
        'line: while let Some(line) = self.lines.pop_front() {
            let mut node = opening.fork();
            for (i, actions) in line.iter().enumerate() {
                if i == 0 {
                    if let Some((_, cached)) = self.first.as_ref().filter(|(a, _)| a == actions) {
                        node = cached.fork();
                        continue;
                    }
                }
                let mut frame = Frame::new(model, node, pool, shifts[i], i + 1 == shifts.len())?;
                frame.prefer(pool, actions);
                let Some((plan, mode, floor)) = frame.next(pool, usize::MAX) else {
                    continue 'line;
                };
                model.delivery_floor = floor;
                per_shift[i] += 1;
                let Some(child) = model.evaluate(&frame.node, &plan, shifts[i], 0, true, mode)?
                else {
                    continue 'line;
                };
                if i == 0 && self.first.is_none() {
                    self.first = Some((actions.clone(), child.fork()));
                }
                node = child;
            }
            return Ok(Some(node));
        }
        Ok(None)
    }
}
