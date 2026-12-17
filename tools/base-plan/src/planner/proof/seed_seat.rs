//! Bounded, non-proof neighborhood search on a replayed witness.
//! Rebuild canonical last-period choices, never append extra assignments
//! at the same time. The exact proof still traverses its full domain.
use super::*;
use anyhow::Context as _;

pub(super) struct Refined {
    pub(super) node: Node,
    pub(super) evaluated: usize,
    pub(super) terminal_alternatives_evaluated: usize,
    pub(super) improved_seats: usize,
    pub(super) all_requested_seats_checked: bool,
}

/// A legal edit of the opening crew is replayed through *both* visits.
/// Keep the best known terminal roster by absolute seat, rebuilding only
/// the actual changes relative to each newly reached middle state.
pub(super) fn first_seats(
    model: &mut Model<'_>, opening: &Node, mut best: Node, shifts: &[Shift], pool: &[i64],
    requested: &[String], deadline: Option<Instant>, guide: Option<&envelope::Envelope>,
) -> Result<Refined> {
    let [first, second] = *shifts else { anyhow::bail!("first-seat refinement requires exactly two visits"); };
    ensure!(first.can_plan() && second.can_plan() && first.visit_at_end && second.visit_at_end
        && first.end == second.start && model.options.max_drones == 0 && !model.options.drain_natural_drones
        && model.options.orundum.is_none() && (1..=8).contains(&requested.len()),
        "first-seat refinement requires two continuous planning visits and no drones or orundum");
    let frame = Frame::new(model, opening.fork(), pool, first, false)?;
    let specs = requested.iter().map(|spec| {
        let (slot, number) = spec.strip_prefix("1/").context("expected 1/room:seat")?
            .split_once(':').context("expected 1/room:seat")?;
        let pos = number.parse::<usize>()?.checked_sub(1).context("seat numbers start at one")?;
        let room = frame.rooms.iter().position(|r| r.id == slot && pos < r.current.len())
            .context("invalid first-visit seat")?;
        Ok((room, pos))
    }).collect::<Result<Vec<_>>>()?;
    let mut evaluated = 0;
    let mut terminal_alternatives_evaluated = 0;
    let mut improved_seats = 0;
    let mut all_requested_seats_checked = true;
    let slots = specs.len();
    for (number, (target, seat)) in specs.into_iter().enumerate() {
        let local_deadline = deadline.map(|end| {
            let now = Instant::now();
            now + end.saturating_duration_since(now) / (slots - number) as u32
        });
        if expired(deadline) {
            all_requested_seats_checked = false;
            break;
        }
        let path = best.witness.choices().into_iter().cloned().collect::<Vec<_>>();
        let [initial, terminal] = path.as_slice() else { anyhow::bail!("bad two-visit witness"); };
        let old_middle = frame.evaluate(model, initial.clone(), first, 0)?.context("failed initial seed replay")?;
        let terminal_frame = Frame::new(model, old_middle, pool, second, true)?;
        let old_last = teams(&terminal_frame, terminal, pool);
        let old_teams = teams(&frame, initial, pool);
        let keep = old_teams[target][seat];
        let mut before = model.rank(&best, true);
        let mut improved = false;
        let mut priority = pool.iter().copied().filter(|&id| id != keep).collect::<Vec<_>>();
        let target_room = &frame.rooms[target];
        if let Some(env) = guide {
            priority.sort_by_cached_key(|&id| {
                let candidate = if target_room.manufacturing {
                    let rate = env.work.as_ref().and_then(|w| w.speed.opening_member_rates.get(&id))
                        .copied().flatten().unwrap_or_default();
                    (false, false, rate)
                } else if target_room.control {
                    let gold = env.work.as_ref().is_some_and(|w| w.speed.control_gold.contains(&id));
                    let any = env.work.as_ref().is_some_and(|w| w.speed.control.contains(&id));
                    (gold, any, 0)
                } else if target_room.production {
                    env.long_orders.as_ref().map_or((false, false, 0), |long| long.incumbent_candidate_key(id))
                } else { (false, false, 0) };
                std::cmp::Reverse(candidate)
            });
        }
        for id in priority {
            if expired(local_deadline) {
                all_requested_seats_checked = false;
                break;
            }
            let mut desired = old_teams.clone();
            if id > 0 {
                for room in &mut desired {
                    for member in room { if *member == id { *member = keep; } }
                }
            }
            desired[target][seat] = id;
            let first_choice = for_teams(&frame, initial, &desired, pool);
            if !frame.accepts(&first_choice, pool, model.staff_limit(&frame.node)) { continue; }
            evaluated += 1;
            let Some(middle) = frame.evaluate(model, first_choice, first, 0)? else { continue; };
            let next = Frame::new(model, middle, pool, second, true)?;
            if next.rooms.iter().map(|r| (&r.id, r.current.len()))
                .ne(terminal_frame.rooms.iter().map(|r| (&r.id, r.current.len()))) { continue; }
            let mut alternatives = vec![old_last.clone()];
            // The same seat on both sides of a visit can preserve real
            // warmup. Try that coordinated policy, not only a one-sided
            // change with the old end roster held rigidly fixed.
            let room = &frame.rooms[target].id;
            if let Some(last_target) = next.rooms.iter().position(|r| &r.id == room && seat < r.current.len()) {
                let replaced = old_last[last_target][seat];
                if replaced != id {
                    let mut matched = old_last.clone();
                    if id > 0 {
                        for team in &mut matched {
                            for member in team { if *member == id { *member = replaced; } }
                        }
                    }
                    matched[last_target][seat] = id;
                    alternatives.push(matched);
                }
            }
            for desired_last in alternatives {
                if expired(local_deadline) {
                    all_requested_seats_checked = false;
                    break;
                }
                let last_choice = for_teams(&next, terminal, &desired_last, pool);
                if !next.accepts(&last_choice, pool, model.staff_limit(&next.node)) { continue; }
                terminal_alternatives_evaluated += 1;
                let Some(candidate) = next.evaluate(model, last_choice, second, 0)? else { continue; };
                if model.targets(&candidate).iter().any(|(_, goal, got)| got < goal) { continue; }
                let rank = model.rank(&candidate, true);
                if rank > before {
                    before = rank;
                    best = candidate;
                    improved = true;
                }
            }
        }
        improved_seats += usize::from(improved);
    }
    Ok(Refined { node: best, evaluated, terminal_alternatives_evaluated, improved_seats, all_requested_seats_checked })
}

fn teams(frame: &Frame, template: &Choice, pool: &[i64]) -> Vec<Vec<i64>> {
    frame.rooms.iter().map(|r| template.actions.iter().find_map(|a| match a {
        Action::Assign(slot, ids) if slot == &r.id => Some(ids.clone()),
        _ => None,
    }).unwrap_or_else(|| r.current.iter().map(|&id| pool[id]).collect())).collect()
}

fn for_teams(frame: &Frame, template: &Choice, desired: &[Vec<i64>], pool: &[i64]) -> Choice {
    let mut changed = frame.rooms.iter().zip(desired).filter_map(|(room, team)|
        (!room.current.iter().map(|&i| pool[i]).eq(team.iter().copied()))
            .then(|| Action::Assign(room.id.clone(), team.clone()))
    ).collect::<Vec<_>>();
    changed.sort_unstable();
    let mut actions = template.actions.iter().filter(|a| !matches!(a, Action::Assign(..))).cloned().collect::<Vec<_>>();
    actions.extend(changed);
    Choice { actions, orundum_active: template.orundum_active, delivery_floor: template.delivery_floor }
}

pub(super) fn last_seats(
    model: &mut Model<'_>, opening: &Node, mut best: Node, shifts: &[Shift], pool: &[i64],
    requested: &[String], deadline: Option<Instant>,
) -> Result<Refined> {
    ensure!(!requested.is_empty() && requested.len() <= 8, "request one to eight witness seats");
    ensure!(model.options.max_drones == 0 && !model.options.drain_natural_drones
        && model.options.orundum.is_none(), "witness seat refinement requires no drones or orundum");
    let path = best.witness.choices().into_iter().cloned().collect::<Vec<_>>();
    let (last, earlier) = shifts.split_last().context("missing witness periods")?;
    ensure!(last.can_plan() && last.visit_at_end && path.len() == shifts.len(), "terminal witness must have a planning visit");
    let mut parent = opening.fork();
    let final_visit = shifts.iter().rposition(|shift| shift.visit_at_end);
    for (i, (&shift, choice)) in earlier.iter().zip(&path).enumerate() {
        if expired(deadline) {
            return Ok(Refined { node: best, evaluated: 0, terminal_alternatives_evaluated: 0, improved_seats: 0, all_requested_seats_checked: false });
        }
        let frame = Frame::new(model, parent, pool, shift, final_visit == Some(i))?;
        parent = frame.evaluate(model, choice.clone(), shift, 0)?
            .context("witness prefix failed before seat refinement")?;
    }
    let frame = Frame::new(model, parent, pool, *last, true)?;
    let staff_limit = model.staff_limit(&frame.node);
    let specs = requested.iter().map(|spec| {
        let (slot, number) = spec.split_once(':').context("expected room:seat")?;
        let seat = number.parse::<usize>()?.checked_sub(1).context("seat numbers start at one")?;
        let room = frame.rooms.iter().position(|r| r.id == slot && seat < r.current.len())
            .with_context(|| format!("unavailable terminal witness seat {spec}"))?;
        Ok((room, seat))
    }).collect::<Result<Vec<_>>>()?;
    let mut evaluated = 0;
    let mut terminal_alternatives_evaluated = 0;
    let mut improved_seats = 0;
    let mut all_requested_seats_checked = true;
    'requested: for (target, seat) in specs {
        let last_choice = best.witness.choices().last().copied().context("missing last witness")?.clone();
        let prefix: Vec<_> = last_choice.actions.iter().filter(|a| !matches!(a, Action::Assign(..)))
            .cloned().collect();
        let desired = frame.rooms.iter().map(|r| {
            last_choice.actions.iter().find_map(|a| match a {
                Action::Assign(slot, ids) if slot == &r.id => Some(ids.clone()),
                _ => None,
            }).unwrap_or_else(|| r.current.iter().map(|&id| pool[id]).collect())
        }).collect::<Vec<_>>();
        let mut locations = BTreeMap::new();
        for (room, team) in desired.iter().enumerate() {
            for (position, &id) in team.iter().enumerate() {
                if id > 0 { ensure!(locations.insert(id, (room, position)).is_none(), "duplicate staff in witness"); }
            }
        }
        let old = desired[target][seat];
        let mut before_rank = model.rank(&best, true);
        let mut improved = false;
        for &id in pool.iter().filter(|&&id| id != old) {
            if expired(deadline) {
                improved_seats += usize::from(improved);
                all_requested_seats_checked = false;
                break 'requested;
            }
            let mut teams = desired.clone();
            if let Some(&(room, position)) = locations.get(&id) { teams[room][position] = old; }
            teams[target][seat] = id;
            let mut assignment = frame.rooms.iter().zip(teams).filter_map(|(room, team)| {
                (!room.current.iter().map(|&i| pool[i]).eq(team.iter().copied()))
                    .then(|| Action::Assign(room.id.clone(), team))
            }).collect::<Vec<_>>();
            assignment.sort_unstable();
            let mut actions = prefix.clone();
            actions.extend(assignment);
            let choice = Choice {
                actions, orundum_active: last_choice.orundum_active, delivery_floor: last_choice.delivery_floor,
            };
            if !frame.accepts(&choice, pool, staff_limit) { continue; }
            evaluated += 1;
            terminal_alternatives_evaluated += 1;
            let Some(candidate) = frame.evaluate(model, choice, *last, 0)? else { continue; };
            if model.targets(&candidate).iter().any(|(_, goal, got)| got < goal) { continue; }
            let rank = model.rank(&candidate, true);
            if rank > before_rank {
                before_rank = rank;
                best = candidate;
                improved = true;
            }
        }
        improved_seats += usize::from(improved);
    }
    Ok(Refined { node: best, evaluated, terminal_alternatives_evaluated, improved_seats, all_requested_seats_checked })
}
