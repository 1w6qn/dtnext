//! Bounded, non-proof neighborhood search on a replayed witness.
//! Rebuild canonical last-period choices, never append extra assignments
//! at the same time. The exact proof still traverses its full domain.
use super::*;
use anyhow::Context as _;

pub(super) struct Refined {
    pub(super) node: Node,
    pub(super) evaluated: usize,
    pub(super) improved_seats: usize,
    pub(super) all_requested_seats_checked: bool,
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
            return Ok(Refined { node: best, evaluated: 0, improved_seats: 0, all_requested_seats_checked: false });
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
    Ok(Refined { node: best, evaluated, improved_seats, all_requested_seats_checked })
}
