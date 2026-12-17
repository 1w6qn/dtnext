//! 先生成完整跨班可行解，作为分支定界的下界。速度只改变试算顺序，不能证明支配。
use super::*;

type Line = Vec<Vec<Action>>;

pub(super) struct Guide {
    lines: VecDeque<(Line, bool)>,
    first: VecDeque<(Vec<Action>, Node)>,
    pub(super) projections: usize,
}

// 只用在前一班实际结算后已恢复的候补。八成班长是候补筛选阈值，实际消耗由规则重算。
fn relieve(model: &Model<'_>, state: &mut PlayerState, shift: Shift, actions: &mut Vec<Action>) {
    let duration =
        (shift.end - shift.start) as f64 * rules::mood::MOOD_AP_PER_POINT as f64 / 3600.0;
    let mut busy = BTreeSet::new();
    for r in model.rooms.iter().filter(|r| r.kind != "DORMITORY") {
        busy.extend(room_ids(state, &r.id));
    }
    let mut relief = Vec::new();
    for r in model
        .rooms
        .iter()
        .filter(|r| r.auto_assignment && matches!(r.kind.as_str(), "TRADING" | "MANUFACTURE"))
    {
        let mut team = room_ids(state, &r.id);
        let changed = actions.iter().find_map(|a| match a {
            Action::Formula(slot, id, _) if *slot == r.id => Some(id.clone()),
            _ => None,
        });
        let recipe = changed.clone().or_else(|| current_formula(state, &r.id));
        let target = if recipe
            .as_ref()
            .and_then(|id| model.formulas.get(id))
            .is_some_and(|f| f.item_id == GOLD_BAR)
        {
            "F_GOLD"
        } else {
            "F_EXP"
        };
        let mut replace = Vec::new();
        for (pos, id) in team.iter().enumerate() {
            if changed.is_some()
                || state
                    .get_f64(&["building", "chars", &id.to_string(), "ap"])
                    .unwrap_or_default()
                    < duration * 0.8
            {
                replace.push(pos);
            }
        }
        if replace.is_empty() {
            continue;
        }
        let mut candidates = Vec::new();
        for &(id, skills) in model.shortlist.get(&r.kind).into_iter().flatten() {
            if skills == 0 || busy.contains(&id) {
                continue;
            }
            let key = id.to_string();
            if state
                .get_f64(&["building", "chars", &key, "ap"])
                .unwrap_or_default()
                < duration * 0.8
            {
                continue;
            }
            let Some(op) = state.get(&["troop", "chars", &key]) else {
                continue;
            };
            let buffs = rules::building_skills::active_buffs(
                model.package,
                op["charId"].as_str().unwrap_or_default(),
                level(&op),
                op["evolvePhase"].as_i64().unwrap_or_default(),
                &r.kind,
                false,
            );
            let mut score = 0.0_f64;
            for b in buffs {
                let group = rules::buff_group_key(&b.buff_id);
                if r.kind == "MANUFACTURE" && !b.targets.iter().any(|t| t == target) {
                    continue;
                }
                let p = rules::mood::parse_percent_values(&b.description);
                let direct = p.first().copied().unwrap_or_default();
                let benefit = match group {
                    "trade_ord_spd"
                    | "trade_ord_spd&cost"
                    | "trade_ord_spd&limit"
                    | "trade_ord_spd&par"
                    | "trade_ord_spd_ext"
                    | "trade_ord_spd&multiPar"
                    | "manu_formula_spd"
                    | "manu_formula_spd&cost"
                    | "manu_formula_spd&limit&cost"
                    | "manu_formula_spd&bd"
                    | "manu_prod_spd"
                    | "manu_prod_spd&limit&cost" => direct,
                    "trade_ord_spd&share" => direct * (r.seats - 1) as f64,
                    "trade_ord_spd&dorm&lv" => {
                        direct
                            * model
                                .rooms
                                .iter()
                                .filter(|room| room.kind == "DORMITORY")
                                .map(|room| {
                                    state
                                        .get_i64(&["building", "roomSlots", &room.id, "level"])
                                        .unwrap_or_default()
                                })
                                .sum::<i64>() as f64
                    }
                    "manu_prod_spd&bd" => p.iter().sum(),
                    _ => 0.0,
                };
                score = score.max(benefit);
            }
            if score > 0.0 {
                candidates.push((std::cmp::Reverse((score * 10000.0).round() as i64), id));
            }
        }
        candidates.sort_unstable();
        if candidates.is_empty() {
            continue;
        }
        for (pos, (_, id)) in replace.into_iter().zip(candidates) {
            team[pos] = id;
            busy.insert(id);
        }
        relief.push(Action::Assign(r.id.clone(), team));
    }
    actions.extend(relief);
}

impl Frame {
    // 把启发式操作还原为本节点的座次与生产选择，再走同一枚举入口。
    // 即使前一班的换人改变了本班可选操作，也不会把树外方案当成证明下界。
    fn prefer(&mut self, pool: &[i64], actions: &[Action]) {
        write_preferred_digits(&mut self.digits, &self.rooms, &self.choices, self.choices_first, pool, actions);
        debug_assert!(self.digits.iter().zip(&self.radix).all(|(d, n)| d < n));
    }
}

fn write_preferred_digits(
    digits: &mut [usize], rooms: &[Roster], choices: &[Vec<Action>],
    choices_first: bool, pool: &[i64], actions: &[Action],
) {
    let mut roster: Vec<_> = rooms.iter().map(|r| r.current.clone()).collect();
    let seats = roster.iter().map(Vec::len).sum::<usize>();
    let (recipe_offset, staff_offset) = if choices_first { (0, choices.len()) } else { (seats, 0) };
    for action in actions {
        if let Action::Assign(id, ids) = action {
            let Some(i) = rooms.iter().position(|r| &r.id == id) else {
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
            for (i, row) in choices.iter().enumerate() {
                if let Some(pos) = row.iter().position(|a| *a == choice) {
                    digits[recipe_offset + i] = pos + 1;
                }
            }
        }
    }
    for ((digit, old), pick) in digits[staff_offset..staff_offset + seats]
        .iter_mut()
        .zip(rooms.iter().flat_map(|r| &r.current))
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

#[cfg(test)]
mod preferred_cursor_tests {
    use super::*;

    #[test]
    fn staff_and_recipe_preferences_follow_their_actual_radices() {
        let rooms = [Roster {
            id: "slot".into(), production: true, manufacturing: true, control: false, current: vec![1, 2],
        }];
        let choices = [vec![Action::Formula("slot".into(), "gold".into(), None)]];
        let actions = [
            Action::Formula("slot".into(), "gold".into(), Some(7)),
            Action::Assign("slot".into(), vec![40, 20]),
        ];
        let pool = [-1, 10, 20, 30, 40];
        for (recipes_first, expected) in [
            (true, [1, 4, 0, 0, 0]), (false, [4, 0, 1, 0, 0]),
        ] {
            let mut digits = [0; 5];
            write_preferred_digits(&mut digits, &rooms, &choices, recipes_first, &pool, &actions);
            assert_eq!(digits, expected);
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

fn production_teams(
    model: &Model<'_>,
    sample: &mut PlayerState,
    shift: Shift,
    profile: &rules::room_speed::ManufactureSpeedCeiling,
    control: &Room,
) -> Vec<Vec<Action>> {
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
    factories.sort_by_key(|r| {
        (sample
            .get_f64(&["building", "rooms", "MANUFACTURE", &r.id, "buff", "speed"])
            .unwrap_or_default()
            * 10000.0)
            .round() as i64
    });
    let mut preferred = Vec::new();
    for &id in &profile.production {
        let key = id.to_string();
        if sample
            .get_f64(&["building", "chars", &key, "ap"])
            .unwrap_or_default()
            < (shift.end - shift.start) as f64 * rules::mood::MOOD_AP_PER_POINT as f64 / 3600.0
            || reserved.contains(&id)
        {
            continue;
        }
        let Some(op) = sample.get(&["troop", "chars", &key]) else {
            continue;
        };
        let buffs = rules::building_skills::active_buffs(
            model.package,
            op["charId"].as_str().unwrap_or_default(),
            level(&op),
            op["evolvePhase"].as_i64().unwrap_or_default(),
            "MANUFACTURE",
            false,
        );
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
    variants
}

impl Guide {
    pub(super) fn local_witness_search(
        model: &Model<'_>, opening: &Node, best: &Node, first: Shift, profile: Option<&rules::room_speed::ManufactureSpeedCeiling>, limit: usize,
    ) -> Result<Self> {
        let base = best.steps.iter().map(replay::start_actions).collect::<Result<Line>>()?;
        let mut lines = VecDeque::new();
        // Compare complete all-gold and mixed routes near the verified incumbent.
        // Keep non-factory workers available to the incumbent's trade/control teams.
        if let Some((profile, gold)) = profile.zip(model.gold_formula.as_ref()).filter(|_| limit > 3) {
            let mut sample = opening.state.fork();
            if model.apply_actions(&mut sample, &base[0], first.start)?.is_some() {
                let factories: Vec<_> = model.rooms.iter().filter(|r| r.kind == "MANUFACTURE" && r.auto_assignment && r.production.options.contains(gold)).collect();
                let mut reserved: BTreeSet<_> = model.rooms.iter().filter(|r| !factories.iter().any(|f| f.id == r.id))
                    .flat_map(|r| room_ids(&mut sample, &r.id)).collect();
                let mut ranked: Vec<_> = profile.opening_member_rates.iter().filter_map(|(&id, &rate)| rate.map(|r| (std::cmp::Reverse(r), id))).collect();
                ranked.sort_unstable();
                let mut crews = Vec::new();
                for room in &factories {
                    let crew: Vec<_> = ranked.iter().map(|&(_, id)| id).filter(|id| !reserved.contains(id)).take(room.seats).collect();
                    reserved.extend(crew.iter().copied());
                    if crew.len() == room.seats { crews.push(Action::Assign(room.id.clone(), crew)); }
                }
                for (all_gold, adjust) in [(true, false), (true, true), (false, true)] {
                    if factories.is_empty() || (adjust && crews.is_empty()) { continue; }
                    let mut candidate = base.clone();
                    if all_gold {
                        for actions in &mut candidate {
                            actions.retain(|a| !matches!(a, Action::Formula(slot, _, _) if factories.iter().any(|r| r.id == *slot)));
                            actions.extend(factories.iter().map(|r| Action::Formula(r.id.clone(), gold.clone(), None)));
                        }
                    }
                    if adjust { candidate[0].extend(crews.iter().cloned()); }
                    if candidate != base { lines.push_back((candidate, false)); }
                }
                if let Some(control) = model.rooms.iter().find(|r| r.kind == "CONTROL" && r.auto_assignment) {
                    let mut centers = profile.control_gold.clone();
                    if !centers.is_empty() && centers.len() <= control.seats && !factories.is_empty() {
                        let mut fixed: BTreeSet<_> = centers.iter().copied().collect();
                        for old in room_ids(&mut sample, &control.id) {
                            if old > 0 && centers.len() < control.seats && fixed.insert(old) { centers.push(old); }
                        }
                        centers.resize(control.seats, -1);
                        fixed.extend(model.rooms.iter().filter(|r| r.kind != "CONTROL" && !factories.iter().any(|f| f.id == r.id))
                            .flat_map(|r| room_ids(&mut sample, &r.id)));
                        let mut candidate = base.clone();
                        for actions in &mut candidate {
                            actions.retain(|a| !matches!(a, Action::Formula(slot, _, _) if factories.iter().any(|r| r.id == *slot)));
                            actions.extend(factories.iter().map(|r| Action::Formula(r.id.clone(), gold.clone(), None)));
                            actions.push(Action::Assign(control.id.clone(), centers.clone()));
                        }
                        for room in &factories {
                            let crew: Vec<_> = ranked.iter().map(|&(_, id)| id).filter(|id| !fixed.contains(id)).take(room.seats).collect();
                            fixed.extend(crew.iter().copied());
                            if crew.len() == room.seats {
                                for actions in &mut candidate { actions.push(Action::Assign(room.id.clone(), crew.clone())); }
                            }
                        }
                        lines.push_back((candidate, false));
                    }
                }
            }
        }
        // Order queues and partial batches belong to slots, not to workers.
        // Exchange complete crews to test those timing differences without
        // inventing orders or altering the configured settlement policy.
        if base.len() == 2 && limit >= 12 {
            let floors = lines.len() + (limit / 3).min(12);
            let mut sample = opening.state.fork();
            if model.apply_actions(&mut sample, &base[0], first.start)?.is_some() {
                for (period, state) in [(1, &mut best.state.fork()), (0, &mut sample)] {
                    for kind in ["TRADING", "MANUFACTURE"] {
                        let rooms: Vec<_> = model.rooms.iter().filter(|r| r.auto_assignment && r.kind == kind).collect();
                        for (i, a) in rooms.iter().enumerate() {
                            for b in &rooms[i + 1..] {
                                if lines.len() >= floors || a.seats != b.seats { continue; }
                                let x = room_ids(state, &a.id);
                                let y = room_ids(state, &b.id);
                                if x == y { continue; }
                                let mut candidate = base.clone();
                                candidate[period].push(Action::Assign(a.id.clone(), y));
                                candidate[period].push(Action::Assign(b.id.clone(), x));
                                lines.push_back((candidate, false));
                            }
                        }
                    }
                }
            }
        }
        if base.len() == 2 && limit >= 18 {
            let mut state = best.state.fork();
            let scan = |prefix: &str, state: &mut PlayerState| {
                model.shortlist.get("TRADING").into_iter().flatten().filter_map(|&(id, _)| {
                    let operator = state.get(&["troop", "chars", &id.to_string()])?;
                    let skills = rules::building_skills::active_buffs(model.package,
                        operator["charId"].as_str()?, level(&operator),
                        operator["evolvePhase"].as_i64().unwrap_or_default(), "TRADING", false);
                    skills.iter().any(|b| b.buff_id.starts_with(prefix)).then_some(id)
                }).collect::<Vec<_>>()
            };
            let pairs = [
                (scan("trade_ord_law", &mut state), scan("trade_ord_against", &mut state)),
                (scan("trade_ord_long", &mut state), scan("trade_ord_wt&cost", &mut state)),
            ];
            let floor = (lines.len() + 8).min(limit);
            'supply: for r in model.rooms.iter().filter(|r| r.auto_assignment && r.kind == "TRADING" && r.seats >= 2) {
                let original = room_ids(&mut state, &r.id);
                for (primary, secondary) in &pairs {
                    let Some(&a) = primary.first() else { continue };
                    for &b in secondary.iter().filter(|&&b| b != a).take(2) {
                        if lines.len() >= floor { break 'supply; }
                        let mut team = vec![a, b];
                        team.extend(original.iter().copied().filter(|&c| c > 0 && c != a && c != b).take(r.seats - 2));
                        team.resize(r.seats, -1);
                        let mut candidate = base.clone();
                        candidate[1].push(Action::Assign(r.id.clone(), team.clone()));
                        lines.push_back((candidate, false));
                        if lines.len() < floor {
                            let mut candidate = base.clone();
                            for actions in &mut candidate { actions.push(Action::Assign(r.id.clone(), team.clone())); }
                            lines.push_back((candidate, false));
                        }
                    }
                }
            }
        }
        'shifts: for (i, actions) in base.iter().enumerate().rev() {
            for j in 0..actions.len() {
                if lines.len() == limit { break 'shifts; }
                let mut candidate = base.clone();
                candidate[i].remove(j);
                lines.push_back((candidate, false));
            }
        }
        Ok(Self { lines, first: VecDeque::new(), projections: 0 })
    }

    pub(super) fn new(
        model: &Model<'_>,
        opening: &Node,
        seed: &Node,
        first_shift: Shift,
        count: usize,
        profile: Option<&rules::room_speed::ManufactureSpeedCeiling>,
    ) -> Result<Self> {
        let start = first_shift.start;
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
                lines: lines.into_iter().map(|line| (line, false)).collect(),
                first: VecDeque::new(),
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
        let mut breach = BTreeSet::new();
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
                        if buffs
                            .iter()
                            .any(|b| b.buff_id.starts_with("trade_ord_against"))
                        {
                            breach.insert(id);
                        }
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
        // 中枢技能可能需要搭档，单换一人测不到组合收益。保留原班和高价订单两类起点。
        let mut rotations = Vec::new();
        if let Some((profile, control)) = profile.zip(
            model
                .rooms
                .iter()
                .find(|r| r.auto_assignment && r.kind == "CONTROL"),
        ) {
            let variants = production_teams(model, &mut sample, first_shift, profile, control);
            // 用同一位高价订单干员搭配不同房间的违约订单干员。后者能提高每单消耗的
            // 赤金数量，在制造加速后可以少留一批尚未变现的库存。
            let mut paired = Vec::new();
            for line in &premium {
                let mut seen = BTreeSet::new();
                for (_, _, slot, _, id, actions) in &swaps {
                    if !breach.contains(id)
                        || !model
                            .rooms
                            .iter()
                            .any(|r| r.id == *slot && r.kind == "TRADING")
                        || line[0]
                            .iter()
                            .any(|a| matches!(a,Action::Assign(s,_) if s==slot))
                        || !seen.insert(slot)
                    {
                        continue;
                    }
                    let mut next = line.clone();
                    next[0].extend_from_slice(actions);
                    paired.push(next);
                }
            }
            let mut coordinated = Vec::new();
            if let Some(variant) = variants.get(1) {
                for first in std::iter::once(&base).chain(&paired).chain(&premium) {
                    let mut line = first.clone();
                    line[0].extend_from_slice(variant);
                    coordinated.push(line.clone());
                    if line.len() > 1 {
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
                        rotations.push(line.clone());
                    }
                    if let Some(gold) = &model.gold_formula {
                        for r in model
                            .rooms
                            .iter()
                            .filter(|r| r.production.options.contains(gold))
                        {
                            line[0].push(Action::Formula(r.id.clone(), gold.clone(), None));
                        }
                        coordinated.push(line);
                    }
                }
            }
            // 少做一次换方可能多收一批记录。与转产赤金的方案共用同一首班结果。
            for i in 0..rotations.len() {
                let mut keep = rotations[i].clone();
                for actions in &mut keep[1..] {
                    actions.retain(|a| !matches!(a, Action::Formula(..)));
                }
                if keep != rotations[i] {
                    rotations.push(keep);
                }
            }
            for (i, variant) in variants.into_iter().enumerate() {
                if i == 1 {
                    lines.extend(coordinated.drain(..));
                }
                for first in std::iter::once(&base).chain(&premium) {
                    if lines.len() >= count {
                        break;
                    }
                    let mut line = first.clone();
                    line[0].extend_from_slice(&variant);
                    lines.push_back(line.clone());
                    if line.len() > 1 {
                        for actions in &mut line[1..] {
                            actions.retain(|a| !matches!(a, Action::Formula(..)));
                        }
                        if !lines.contains(&line) {
                            lines.push_back(line);
                        }
                    }
                }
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
        let mut lines: VecDeque<_> = lines.into_iter().map(|line| (line, false)).collect();
        let at = lines.len().min(count * 2 / 3);
        let tail = lines.split_off(at);
        lines.extend(rotations.into_iter().map(|line| (line, true)));
        lines.extend(tail);
        lines.truncate(count);
        Ok(Self {
            lines,
            first: VecDeque::new(),
            projections,
        })
    }

    // 部分首班复用会留下引导限额。以已经完整结算的最佳班表为起点，
    // 尝试换方站的计数组合和长单站的暖机搭档，再按真实订单与心情比较。
    pub(super) fn refine(&mut self, model: &Model<'_>, best: &Node, limit: usize) -> Result<()> {
        if limit == 0 {
            return Ok(());
        }
        let base = best
            .steps
            .iter()
            .map(replay::start_actions)
            .collect::<Result<Line>>()?;
        let mut state = best.state.fork();
        let mut special = Vec::new();
        let mut long = BTreeSet::new();
        let mut partners = BTreeMap::new();
        for kind in ["MANUFACTURE", "TRADING"] {
            for &(id, skills) in model.shortlist.get(kind).into_iter().flatten() {
                if skills == 0 {
                    continue;
                }
                let Some(op) = state.get(&["troop", "chars", &id.to_string()]) else {
                    continue;
                };
                let buffs = rules::building_skills::active_buffs(
                    model.package,
                    op["charId"].as_str().unwrap_or_default(),
                    level(&op),
                    op["evolvePhase"].as_i64().unwrap_or_default(),
                    kind,
                    false,
                );
                if buffs.iter().any(|b| {
                    matches!(
                        rules::buff_group_key(&b.buff_id),
                        "manu_skill_spd1" | "manu_skill_change"
                    )
                }) {
                    special.push(id);
                }
                for b in buffs {
                    let group = rules::buff_group_key(&b.buff_id);
                    if group == "trade_ord_long" {
                        long.insert(id);
                    }
                    if matches!(
                        group,
                        "trade_ord_wt&cost"
                            | "trade_ord_spd&share"
                            | "trade_ord_spd&dorm&lv"
                            | "trade_ord_spd&gold"
                            | "trade_ord_spd&multiPar"
                            | "trade_ord_spd&cost"
                    ) {
                        partners.entry(b.buff_id).or_insert(id);
                    }
                }
            }
        }
        let mut choices = Vec::new();
        for r in model.rooms.iter().filter(|r| r.auto_assignment) {
            let team = room_ids(&mut state, &r.id);
            if r.kind == "MANUFACTURE"
                && r.seats == special.len()
                && !special.is_empty()
                && base.last().is_some_and(|actions| {
                    actions
                        .iter()
                        .any(|a| matches!(a,Action::Formula(slot,_,_) if *slot==r.id))
                })
            {
                choices.insert(0, Action::Assign(r.id.clone(), special.clone()));
            }
            if r.kind == "TRADING" && team.iter().any(|id| long.contains(id)) {
                for &id in partners.values() {
                    if team.contains(&id) {
                        continue;
                    }
                    for (i, old) in team.iter().enumerate() {
                        if long.contains(old) {
                            continue;
                        }
                        let mut alt = team.clone();
                        alt[i] = id;
                        choices.push(Action::Assign(r.id.clone(), alt));
                    }
                }
            }
        }
        // Follow the current feasible witness, not only the heuristic's
        // opening mixture. A recipe can change the whole settlement even when
        // the staffing projection is identical (stock and partial batches).
        let recipe_budget = limit.div_ceil(2);
        let mut recipes = Vec::new();
        'recipes: for (period, actions) in base.iter().enumerate().rev() {
            for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let existing = actions.iter().find_map(|action| match action {
                    Action::Formula(slot, recipe, _) if slot == &room.id => Some(recipe),
                    _ => None,
                });
                for recipe in std::iter::once(None).chain(room.production.options.iter().map(Some)) {
                    if recipes.len() >= recipe_budget {
                        break 'recipes;
                    }
                    if existing == recipe {
                        continue;
                    }
                    let mut line = base.clone();
                    line[period].retain(
                        |a| !matches!(a, Action::Formula(slot, _, _) if slot == &room.id),
                    );
                    if let Some(recipe) = recipe {
                        line[period].push(Action::Formula(room.id.clone(), recipe.clone(), None));
                    }
                    recipes.push(line);
                }
            }
        }
        let used = recipes.len();
        self.lines.extend(recipes.into_iter().map(|line| (line, false)));
        for choice in choices.into_iter().take(limit - used) {
            let mut line = base.clone();
            if let Some(actions) = line.last_mut() {
                actions.push(choice);
                self.lines.push_back((line, false));
            }
        }
        Ok(())
    }

    pub(super) fn next(
        &mut self,
        model: &mut Model<'_>,
        opening: &Node,
        pool: &[i64],
        shifts: &[Shift],
        per_shift: &mut [usize],
        deadline: Option<Instant>,
    ) -> Result<Option<Node>> {
        'line: while let Some((mut line, rotate)) = self.lines.pop_front() {
            if expired(deadline) { return Ok(None); }
            let mut node = opening.fork();
            for (i, actions) in line.iter_mut().enumerate() {
                if expired(deadline) { return Ok(None); }
                if rotate && i > 0 {
                    relieve(model, &mut node.state, shifts[i], actions);
                }
                if i == 0 {
                    if let Some((_, cached)) = self.first.iter().find(|(a, _)| a == actions) {
                        node = cached.fork();
                        continue;
                    }
                }
                let mut frame = Frame::new(model, node, pool, shifts[i], i + 1 == shifts.len())?;
                frame.prefer(pool, actions);
                let Some(choice) = frame.next(pool, usize::MAX) else {
                    continue 'line;
                };
                per_shift[i] += 1;
                let Some(child) = frame.evaluate(model, choice, shifts[i], 0)?
                else {
                    continue 'line;
                };
                if i == 0 && shifts.len() > 1 {
                    if self.first.len() == 16 {
                        self.first.pop_front();
                    }
                    self.first.push_back((actions.clone(), child.fork()));
                }
                node = child;
            }
            return Ok(Some(node));
        }
        Ok(None)
    }
}
