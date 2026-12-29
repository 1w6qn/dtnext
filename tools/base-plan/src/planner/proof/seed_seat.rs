//! Bounded, non-proof neighborhood search on a replayed witness.
//! Rebuild canonical last-period choices, never append extra assignments
//! at the same time. The exact proof still traverses its full domain.
use super::*;
use anyhow::Context as _;

#[derive(Default)]
pub(super) struct SeedSeatStats {
    pub(super) evaluated: usize,
    pub(super) terminal_alternatives_evaluated: usize,
    pub(super) improved_seats: usize,
    pub(super) all_requested_seats_checked: bool,
}

pub(super) struct Refined {
    pub(super) node: Node,
    pub(super) stats: SeedSeatStats,
    rank: candidates::Rank,
}

impl Refined {
    fn new(model: &Model<'_>, node: Node) -> Self {
        Self {
            rank: model.rank(&node, true),
            node,
            stats: SeedSeatStats {
                all_requested_seats_checked: true,
                ..Default::default()
            },
        }
    }

    fn evaluate_terminal(
        &mut self,
        model: &mut Model<'_>,
        frame: &Frame,
        choice: Choice,
        shift: Shift,
    ) -> Result<()> {
        self.stats.terminal_alternatives_evaluated += 1;
        let Some(candidate) = frame.evaluate(model, choice, shift, 0)? else {
            return Ok(());
        };
        if !model.meets_targets(&candidate) {
            return Ok(());
        }
        let rank = model.rank(&candidate, true);
        if rank > self.rank {
            self.rank = rank;
            self.node = candidate;
        }
        Ok(())
    }
}

fn swap_into(teams: &[Vec<i64>], target: usize, seat: usize, id: i64) -> Vec<Vec<i64>> {
    let mut desired = teams.to_vec();
    if id > 0 {
        for member in desired.iter_mut().flatten() {
            if *member == id {
                *member = teams[target][seat];
            }
        }
    }
    desired[target][seat] = id;
    desired
}

fn requested_seats(
    frame: &Frame,
    requested: &[String],
    first: bool,
) -> Result<Vec<(usize, usize)>> {
    requested
        .iter()
        .map(|spec| {
            let (slot, number) = if first {
                spec.strip_prefix("1/")
                    .and_then(|s| s.split_once(':'))
                    .context("expected 1/room:seat")?
            } else {
                spec.split_once(':').context("expected room:seat")?
            };
            let seat = number
                .parse::<usize>()?
                .checked_sub(1)
                .context("seat numbers start at one")?;
            let room = frame
                .rooms
                .iter()
                .position(|r| r.id == slot && seat < r.current.len());
            let room = if first {
                room.context("invalid first-visit seat")?
            } else {
                room.with_context(|| format!("unavailable terminal witness seat {spec}"))?
            };
            Ok((room, seat))
        })
        .collect()
}

/// A legal edit of the opening crew is replayed through *both* visits.
/// Keep the best known terminal roster by absolute seat, rebuilding only
/// the actual changes relative to each newly reached middle state.
pub(super) fn first_seats(
    model: &mut Model<'_>,
    opening: &Node,
    best: Node,
    shifts: &[Shift],
    pool: &[i64],
    requested: &[String],
    deadline: Option<Instant>,
    guide: Option<&envelope::Envelope>,
) -> Result<Refined> {
    let [first, second] = *shifts else {
        anyhow::bail!("first-seat refinement requires exactly two visits");
    };
    ensure!(
        first.can_plan()
            && second.can_plan()
            && first.visit_at_end
            && second.visit_at_end
            && first.end == second.start
            && !model.options.uses_drones_or_orundum()
            && (1..=8).contains(&requested.len()),
        "first-seat refinement requires two continuous planning visits and no drones or orundum"
    );
    let frame = Frame::new(model, opening.fork(), pool, first, false)?;
    let specs = requested_seats(&frame, requested, true)?;
    let mut refined = Refined::new(model, best);
    let slots = specs.len();
    for (number, (target, seat)) in specs.into_iter().enumerate() {
        let local_deadline = deadline.map(|end| {
            let now = Instant::now();
            now + end.saturating_duration_since(now) / (slots - number) as u32
        });
        if expired(deadline) {
            refined.stats.all_requested_seats_checked = false;
            break;
        }
        let path = refined
            .node
            .witness
            .choices()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let [initial, terminal] = path.as_slice() else {
            anyhow::bail!("bad two-visit witness");
        };
        let old_middle = frame
            .evaluate(model, initial.clone(), first, 0)?
            .context("failed initial seed replay")?;
        let terminal_frame = Frame::new(model, old_middle, pool, second, true)?;
        let old_last = teams(&terminal_frame, terminal, pool);
        let old_teams = teams(&frame, initial, pool);
        let keep = old_teams[target][seat];
        let before = refined.rank;
        let mut priority = pool
            .iter()
            .copied()
            .filter(|&id| id != keep)
            .collect::<Vec<_>>();
        let target_room = &frame.rooms[target];
        if let Some(env) = guide {
            priority.sort_by_cached_key(|&id| {
                let candidate = if target_room.manufacturing {
                    let rate = env
                        .work
                        .as_ref()
                        .and_then(|w| w.speed.opening_member_rates.get(&id))
                        .copied()
                        .flatten()
                        .unwrap_or_default();
                    (false, false, rate)
                } else if target_room.control {
                    let gold = env
                        .work
                        .as_ref()
                        .is_some_and(|w| w.speed.control_gold.contains(&id));
                    let any = env
                        .work
                        .as_ref()
                        .is_some_and(|w| w.speed.control.contains(&id));
                    (gold, any, 0)
                } else if target_room.production {
                    env.long_orders
                        .as_ref()
                        .map_or((false, false, 0), |long| long.incumbent_candidate_key(id))
                } else {
                    (false, false, 0)
                };
                std::cmp::Reverse(candidate)
            });
        }
        for id in priority {
            if expired(local_deadline) {
                refined.stats.all_requested_seats_checked = false;
                break;
            }
            let desired = swap_into(&old_teams, target, seat, id);
            let first_choice = for_teams(&frame, initial, desired, pool);
            if !frame.accepts(&first_choice, pool, model.staff_limit(&frame.node)) {
                continue;
            }
            refined.stats.evaluated += 1;
            let Some(middle) = frame.evaluate(model, first_choice, first, 0)? else {
                continue;
            };
            let next = Frame::new(model, middle, pool, second, true)?;
            if next
                .rooms
                .iter()
                .map(|r| (&r.id, r.current.len()))
                .ne(terminal_frame
                    .rooms
                    .iter()
                    .map(|r| (&r.id, r.current.len())))
            {
                continue;
            }
            let mut alternatives = vec![old_last.clone()];
            // The same seat on both sides of a visit can preserve real
            // warmup. Try that coordinated policy, not only a one-sided
            // change with the old end roster held rigidly fixed.
            let room = &frame.rooms[target].id;
            if let Some(last_target) = next
                .rooms
                .iter()
                .position(|r| &r.id == room && seat < r.current.len())
            {
                if old_last[last_target][seat] != id {
                    alternatives.push(swap_into(&old_last, last_target, seat, id));
                }
            }
            for desired_last in alternatives {
                if expired(local_deadline) {
                    refined.stats.all_requested_seats_checked = false;
                    break;
                }
                let last_choice = for_teams(&next, terminal, desired_last, pool);
                if !next.accepts(&last_choice, pool, model.staff_limit(&next.node)) {
                    continue;
                }
                refined.evaluate_terminal(model, &next, last_choice, second)?;
            }
        }
        refined.stats.improved_seats += usize::from(refined.rank > before);
    }
    Ok(refined)
}

fn teams(frame: &Frame, template: &Choice, pool: &[i64]) -> Vec<Vec<i64>> {
    frame
        .rooms
        .iter()
        .map(|r| {
            template
                .actions
                .iter()
                .find_map(|a| match a {
                    Action::Assign(slot, ids) if slot == &r.id => Some(ids.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| r.current.iter().map(|&id| pool[id]).collect())
        })
        .collect()
}

fn for_teams(frame: &Frame, template: &Choice, desired: Vec<Vec<i64>>, pool: &[i64]) -> Choice {
    let mut changed = frame
        .rooms
        .iter()
        .zip(desired)
        .filter_map(|(room, team)| {
            (!room
                .current
                .iter()
                .map(|&i| pool[i])
                .eq(team.iter().copied()))
            .then(|| Action::Assign(room.id.clone(), team))
        })
        .collect::<Vec<_>>();
    changed.sort_unstable();
    let mut actions = template
        .actions
        .iter()
        .filter(|a| !matches!(a, Action::Assign(..)))
        .cloned()
        .collect::<Vec<_>>();
    actions.extend(changed);
    Choice {
        actions,
        orundum_active: template.orundum_active,
        delivery_floor: template.delivery_floor,
    }
}

pub(super) fn last_seats(
    model: &mut Model<'_>,
    opening: &Node,
    best: Node,
    shifts: &[Shift],
    pool: &[i64],
    requested: &[String],
    deadline: Option<Instant>,
) -> Result<Refined> {
    ensure!(
        !requested.is_empty() && requested.len() <= 8,
        "request one to eight witness seats"
    );
    ensure!(
        !model.options.uses_drones_or_orundum(),
        "witness seat refinement requires no drones or orundum"
    );
    let mut refined = Refined::new(model, best);
    let path = refined.node.witness.choices();
    let (last, earlier) = shifts.split_last().context("missing witness periods")?;
    ensure!(
        last.can_plan() && last.visit_at_end && path.len() == shifts.len(),
        "terminal witness must have a planning visit"
    );
    let mut parent = opening.fork();
    for (&shift, choice) in earlier.iter().zip(path) {
        if expired(deadline) {
            refined.stats.all_requested_seats_checked = false;
            return Ok(refined);
        }
        let frame = Frame::new(model, parent, pool, shift, false)?;
        parent = frame
            .evaluate(model, choice.clone(), shift, 0)?
            .context("witness prefix failed before seat refinement")?;
    }
    let frame = Frame::new(model, parent, pool, *last, true)?;
    let staff_limit = model.staff_limit(&frame.node);
    for (target, seat) in requested_seats(&frame, requested, false)? {
        let last_choice = refined
            .node
            .witness
            .choices()
            .last()
            .copied()
            .context("missing last witness")?
            .clone();
        let desired = teams(&frame, &last_choice, pool);
        let mut locations = BTreeMap::new();
        for (room, team) in desired.iter().enumerate() {
            for (position, &id) in team.iter().enumerate() {
                if id > 0 {
                    ensure!(
                        locations.insert(id, (room, position)).is_none(),
                        "duplicate staff in witness"
                    );
                }
            }
        }
        let old = desired[target][seat];
        let before = refined.rank;
        for &id in pool.iter().filter(|&&id| id != old) {
            if expired(deadline) {
                refined.stats.all_requested_seats_checked = false;
                break;
            }
            let mut teams = desired.clone();
            if let Some(&(room, position)) = locations.get(&id) {
                teams[room][position] = old;
            }
            teams[target][seat] = id;
            let choice = for_teams(&frame, &last_choice, teams, pool);
            if !frame.accepts(&choice, pool, staff_limit) {
                continue;
            }
            refined.stats.evaluated += 1;
            refined.evaluate_terminal(model, &frame, choice, *last)?;
        }
        refined.stats.improved_seats += usize::from(refined.rank > before);
        if !refined.stats.all_requested_seats_checked {
            break;
        }
    }
    Ok(refined)
}
