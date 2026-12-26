use super::*;
use candidates::Rank;
use envelope::{Ceiling, Envelope};
use gold_requirement::{GoldRequirement, OpeningPremium};

mod audit;
mod branches;
mod enumeration;
mod opening;
mod report;
mod warmup;
mod witness;

struct ProofPlan<'a> {
    request: Request,
    shifts: &'a [Shift],
    budget: i64,
    started: Instant,
    deadline: Option<Instant>,
    journal: Option<journal::Journal>,
    retained: Option<Frontier>,
    order: u32,
    baseline: Node,
    opening: Node,
    cap: usize,
    pool: Vec<i64>,
    room_ids: Vec<String>,
    seat_count: usize,
    last_visit: Option<usize>,
    visits: Vec<i64>,
    seconds: Vec<i64>,
}

struct RootBounds {
    envelope: Option<Rc<Envelope>>,
    ceiling: Option<Ceiling>,
    opening_gold: Option<GoldRequirement>,
    independent_opening_trade: Option<OpeningPremium>,
    opening_gold_diagnostic: Value,
    used_comparison_work: bool,
}

impl RootBounds {
    fn opening_premium(&self) -> Option<&OpeningPremium> {
        self.opening_gold
            .as_ref()
            .and_then(|g| g.first_premium.as_ref())
            .or(self.independent_opening_trade.as_ref())
    }

    fn recipes(&self) -> Option<&work::RecipeCases> {
        self.ceiling.as_ref()?.recipe_cases.as_ref()
    }

    fn work(&self) -> Option<&work::Work> {
        self.envelope.as_ref()?.work.as_ref()
    }
}

struct SeedSeatStats {
    evaluated: usize,
    terminal_alternatives_evaluated: usize,
    improved_seats: usize,
    all_requested_seats_checked: bool,
}

struct Witness {
    claimed_rank: Option<Rank>,
    scoped_reference: Option<Rank>,
    shared_seed_replay: bool,
    seed_seat_stats: Option<SeedSeatStats>,
}

#[derive(Default)]
struct Warmup {
    beam: Option<Result<search::SearchResult>>,
    projections: usize,
    first_witness_evaluations: usize,
    guided: usize,
    deletion_trials: usize,
    zero_action_split: bool,
}

#[derive(Default)]
struct Evaluations {
    per_shift: Vec<usize>,
    evaluated: usize,
    rejected: usize,
    merged: usize,
    pruned: usize,
    recipe_pruned: usize,
    recipe_prefix_pruned: usize,
    opening_staff_pruned: usize,
    opening_cohort_pruned: usize,
    partial_factory_pruned: usize,
    production_cohort_pruned: usize,
    prunes: Prunes,
    first_boundary: FirstTurnBoundary,
}

struct Exploration {
    stack: Vec<Frame>,
    scope_recipe_ceiling: Option<Option<Rank>>,
    cell_radices: Option<Vec<usize>>,
    exact_first: bool,
    tail_radices: Option<Vec<usize>>,
    active_root_digits: Option<Vec<usize>>,
    cutoff: &'static str,
    budget_ceiling: Option<Rank>,
}

struct SearchOutcome {
    bounds: RootBounds,
    incumbent: Incumbent,
    witness: Witness,
    warmup: Warmup,
    stats: Evaluations,
    exploration: Exploration,
}

pub(in crate::planner) fn run(
    model: &mut Model<'_>,
    initial: Node,
    shifts: &[Shift],
    budget: i64,
    request: Request,
) -> Result<(search::SearchResult, Proof)> {
    let plan = ProofPlan::new(model, &initial, shifts, budget, request)?;
    let mut bounds = plan.root_bounds(model, &initial)?;
    let mut incumbent = Incumbent::default();
    let witness = plan.replay_witness(model, &mut bounds, &mut incumbent)?;
    let mut evaluations = Evaluations {
        per_shift: vec![0; shifts.len()],
        ..Evaluations::default()
    };
    let warmup = plan.warm_up(
        model,
        &mut bounds,
        &mut incumbent,
        witness.claimed_rank,
        &mut evaluations,
    )?;
    let exploration = plan.explore(
        model,
        initial,
        &bounds,
        &mut incumbent,
        witness.claimed_rank,
        &mut evaluations,
    )?;
    let outcome = SearchOutcome {
        bounds,
        incumbent,
        witness,
        warmup,
        stats: evaluations,
        exploration,
    };
    plan.finish(model, outcome)
}

impl<'a> ProofPlan<'a> {
    fn new(
        model: &mut Model<'_>,
        initial: &Node,
        shifts: &'a [Shift],
        budget: i64,
        mut request: Request,
    ) -> Result<Self> {
        let started = Instant::now();
        let deadline = request
            .time_limit_ms
            .and_then(|ms| started.checked_add(Duration::from_millis(ms)));
        let (journal, retained) = continuation(&mut request, shifts.len())?;
        let order = retained
            .as_ref()
            .map_or(request.cursor_version, |p| p.version);
        let cap = model.staff_limit(initial);
        let rooms: Vec<_> = model
            .rooms
            .iter()
            .filter(|r| r.auto_assignment && cap > 0)
            .collect();
        let mut baseline = initial.fork();
        let opening = initial.fork();
        let mut pool = vec![-1];
        pool.extend(reference::eligible_staff(&rooms, &mut baseline.state)?);
        let room_ids: Vec<_> = rooms.iter().map(|r| r.id.clone()).collect();
        let seat_count = rooms.iter().map(|r| r.seats).sum::<usize>();
        model.delivery_floor = model.reserve;
        for &shift in shifts {
            ensure!(
                !expired(deadline),
                "proof hit the soft time limit during baseline; no proof was issued"
            );
            baseline = model
                .evaluate(&baseline, &[], shift, 0, false, None)?
                .ok_or_else(|| {
                    anyhow::anyhow!("existing assignment violates the opening gold reserve")
                })?;
        }
        let last_visit = shifts.iter().rposition(|s| s.visit_at_end);
        let mut visits = vec![0_i64; shifts.len() + 1];
        let mut seconds = vec![0_i64; shifts.len() + 1];
        for (i, s) in shifts.iter().enumerate().rev() {
            visits[i] = visits[i + 1] + i64::from(s.visit_at_end);
            seconds[i] = if visits[i] == 0 {
                0
            } else {
                seconds[i + 1] + s.end - s.start
            };
        }
        Ok(Self {
            request,
            shifts,
            budget,
            started,
            deadline,
            journal,
            retained,
            order,
            baseline,
            opening,
            cap,
            pool,
            room_ids,
            seat_count,
            last_visit,
            visits,
            seconds,
        })
    }

    fn terminal(&self, i: usize) -> bool {
        i + 1 == self.shifts.len() || self.last_visit == Some(i)
    }

    fn scoped(&self) -> bool {
        self.request.root_cell.is_some()
    }

    fn tail(&self) -> Option<&RootCell> {
        self.request.root_cell.as_ref()?.tail.as_deref()
    }

    fn checking(&self) -> bool {
        self.request.verification.is_some()
    }

    fn resumed(&self) -> bool {
        self.retained.is_some()
    }

    fn frame(&self, model: &Model<'_>, node: Node, i: usize) -> Result<Frame> {
        Frame::with_order(
            model,
            node,
            &self.pool,
            self.shifts[i],
            self.terminal(i),
            self.order,
        )
    }

    fn ceiling_at(
        &self,
        model: &Model<'_>,
        node: &Node,
        env: &Envelope,
        i: usize,
        actions: Option<work::OpeningConstraint<'_>>,
    ) -> Ceiling {
        env.ceiling(
            model,
            node,
            self.visits[i],
            &self.shifts[i..],
            self.seconds[i],
            false,
            actions,
        )
    }

    fn validate_terminal_shape(
        &self,
        model: &mut Model<'_>,
        opening: &Node,
        scope: &RootCell,
    ) -> Result<Vec<usize>> {
        let deadline = self.deadline;
        ensure!(
            !expired(deadline),
            "proof hit the soft time limit during baseline terminal-shape replay"
        );
        let mut root = self.frame(model, opening.fork(), 0)?;
        root.enter_cell(scope)?;
        let cap = model.staff_limit(&root.node);
        let choice = root.next(&self.pool, cap).ok_or_else(|| {
            anyhow::anyhow!("first vector is canonically illegal; submit its bare cell")
        })?;
        let node = root
            .evaluate(model, choice, self.shifts[0], self.budget)?
            .ok_or_else(|| {
                anyhow::anyhow!("first vector has no terminal state; submit its bare cell")
            })?;
        ensure!(
            !expired(deadline),
            "proof hit the soft time limit during baseline terminal-shape replay"
        );
        let child = self.frame(model, node, 1)?;
        scope
            .tail
            .as_deref()
            .expect("shape validation is only for nested cells")
            .compile(&child.radix)?;
        ensure!(
            !expired(deadline),
            "proof hit the soft time limit during baseline terminal-shape validation"
        );
        Ok(child.radix)
    }
}

fn continuation(
    request: &mut Request,
    periods: usize,
) -> Result<(Option<journal::Journal>, Option<Frontier>)> {
    let checking = request.verification.is_some();
    let scoped = request.root_cell.is_some();
    let tail = request.root_cell.as_ref().and_then(|r| r.tail.as_deref());
    ensure!(
        tail.is_none() || periods == 2,
        "a nested cell needs exactly two modeled decision frames"
    );
    ensure!(
        request.preparation.is_none() || scoped,
        "shared preparation is only valid for fresh root cells"
    );
    ensure!(
        !scoped || (!checking && !request.resume && request.journal.is_none()),
        "a root proof cell must start fresh"
    );
    ensure!(
        request.journal.is_none() || (!checking && !request.resume),
        "an exploration journal cannot be combined with proof verification or report resume"
    );
    let (journal, journal_progress) = match request.journal.as_ref() {
        Some(path) => {
            let (file, progress) = journal::Journal::open(path)?;
            let progress = match progress {
                Some(journal::Entry::Pending(progress)) => Some(progress),
                Some(journal::Entry::Exhausted {
                    binding: prior,
                    unpruned: mode,
                }) => {
                    ensure!(
                        prior == request.binding && mode == request.unpruned,
                        "搜索前沿与当前输入或枚举模式不一致"
                    );
                    anyhow::bail!(
                        "exploration journal has no pending cursor; run without it for independent proof"
                    );
                }
                None => None,
            };
            (Some(file), progress)
        }
        None => (None, None),
    };
    let retained = if request.resume {
        Some(
            request
                .seed
                .as_mut()
                .and_then(|report| report.optimality_proof.exploration_frontier.take())
                .ok_or_else(|| anyhow::anyhow!("报告没有待续查的搜索前沿"))?,
        )
    } else {
        journal_progress
    };
    if let Some(progress) = &retained {
        ensure!(
            matches!(progress.version, 1..=4)
                && progress.binding == request.binding
                && progress.unpruned == request.unpruned,
            "搜索前沿与当前输入或枚举模式不一致"
        );
        ensure!(
            !checking
                && progress.path.len() + 1 == progress.cursors.len()
                && progress.cursors.len() <= periods,
            "搜索前沿深度无效"
        );
    }
    Ok((journal, retained))
}

impl Choice {
    fn assigned_crew(&self, room_id: &str) -> Option<&[i64]> {
        self.actions.iter().find_map(|action| match action {
            Action::Assign(slot, crew) if slot == room_id => Some(crew.as_slice()),
            _ => None,
        })
    }
}

#[derive(Clone, Copy)]
struct FactoryProbe<'a> {
    work: &'a work::Work,
    mask: usize,
    rates: &'a [i64],
    pairs: Option<&'a [Option<Vec<i64>>]>,
}

impl FactoryProbe<'_> {
    fn observe(self, state: &mut PlayerState, start: i64) -> work::ObservedFactoryCaps {
        self.work
            .observed_factory_caps(state, self.mask, start, self.rates, self.pairs)
    }
}
