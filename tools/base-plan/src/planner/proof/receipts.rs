mod cell {
    //! Mixed-radix work cells, without ever flattening the whole layout.
    use anyhow::{Result, ensure};
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(crate) struct RootCell {
        pub(crate) prefix: Vec<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) next_digit: Option<[usize; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(crate) tail: Option<Box<RootCell>>,
    }

    pub(crate) struct CellBounds {
        pub(crate) fixed_prefix_len: usize,
        pub(crate) lower: Vec<usize>,
        // None is the sentinel immediately after the final complete digit vector.
        pub(crate) upper: Option<Vec<usize>>,
    }

    impl CellBounds {
        pub(crate) fn contains(&self, digits: &[usize]) -> bool {
            digits >= self.lower.as_slice()
                && self.upper.as_ref().is_none_or(|hi| digits < hi.as_slice())
        }
    }

    fn successor_prefix(prefix: &[usize], radices: &[usize]) -> Option<Vec<usize>> {
        let mut hi = prefix.to_vec();
        while let Some(i) = hi.len().checked_sub(1) {
            if hi[i] + 1 < radices[i] {
                hi[i] += 1;
                hi.resize(radices.len(), 0);
                return Some(hi);
            }
            hi.pop();
        }
        None
    }

    impl RootCell {
        pub(crate) fn is_fixed_vector(&self, radices: &[usize]) -> bool {
            self.next_digit.is_none() && self.prefix.len() == radices.len()
        }

        pub(crate) fn compile(&self, radices: &[usize]) -> Result<CellBounds> {
            if let Some(tail) = &self.tail {
                ensure!(
                    self.is_fixed_vector(radices) && tail.tail.is_none(),
                    "a nested proof cell must fix the complete first frame and has only one tail"
                );
            }
            let depth = self.prefix.len();
            ensure!(
                !radices.is_empty()
                    && !radices.contains(&0)
                    && depth <= radices.len()
                    && self
                        .prefix
                        .iter()
                        .zip(radices)
                        .all(|(digit, radix)| digit < radix),
                "invalid root proof cell prefix outside the canonical frame"
            );
            let mut lower = self.prefix.clone();
            let upper = if let Some([lo, hi]) = self.next_digit {
                ensure!(
                    depth < radices.len() && lo < hi && hi <= radices[depth],
                    "invalid root proof cell next-digit range"
                );
                lower.push(lo);
                if hi == radices[depth] {
                    successor_prefix(&self.prefix, radices)
                } else {
                    let mut next = self.prefix.clone();
                    next.push(hi);
                    next.resize(radices.len(), 0);
                    Some(next)
                }
            } else {
                ensure!(
                    depth > 0,
                    "fixed root proof cell requires a nonempty prefix"
                );
                successor_prefix(&self.prefix, radices)
            };
            lower.resize(radices.len(), 0);
            Ok(CellBounds {
                fixed_prefix_len: depth,
                lower,
                upper,
            })
        }
    }
}

mod certificate {
    //! Recheck an exact schedule, then rule out a better schedule. A digest or flag
    //! in a report does not verify optimality.
    use super::*;
    use anyhow::Context as _;
    use sha2::{Digest, Sha256};

    const SCHEMA: u32 = 1;
    const DOMAIN: &[u8] = b"dtnext/base-plan/fixed-layout-policy/v1\0";

    pub(crate) fn binding(snapshot: &[u8], package: &Package, options: &Options) -> Result<String> {
        let mut h = Sha256::new();
        h.update(DOMAIN);
        h.update(Sha256::digest(snapshot));
        h.update(Sha256::digest(serde_json::to_vec(options)?));
        h.update(Sha256::digest(package.content_hash.as_bytes()));
        h.update(CURRENT_VERSION.to_le_bytes());
        Ok(format!("{:x}", h.finalize()))
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(super) struct Choice {
        pub(super) actions: Vec<Action>,
        pub(super) orundum_active: Option<bool>,
        pub(super) delivery_floor: i64,
    }

    #[derive(Clone, Default)]
    pub(in crate::planner) struct Trace(Option<Rc<Link>>);

    struct Link {
        prior: Trace,
        choice: Choice,
    }

    impl Trace {
        fn append(&mut self, choice: Choice) {
            self.0 = Some(Rc::new(Link {
                prior: self.clone(),
                choice,
            }));
        }

        pub(super) fn choices(&self) -> Vec<&Choice> {
            let mut result = Vec::new();
            let mut link = self.0.as_deref();
            while let Some(p) = link {
                result.push(&p.choice);
                link = p.prior.0.as_deref();
            }
            result.reverse();
            result
        }
    }

    #[derive(Clone)]
    pub(crate) struct Request {
        pub(crate) cursor_version: u32,
        pub(crate) limit: usize,
        pub(crate) time_limit_ms: Option<u64>,
        pub(crate) unpruned: bool,
        pub(crate) binding: String,
        pub(crate) verification: Option<ReportInput>,
        pub(crate) seed: Option<ReportInput>,
        pub(crate) resume: bool,
        pub(crate) journal: Option<std::path::PathBuf>,
        pub(crate) candidate: Option<ReportInput>,
        pub(crate) refine_seed_seats: Vec<String>,
        pub(crate) root_cell: Option<super::RootCell>,
        pub(crate) preparation: Option<std::rc::Rc<super::RootPreparation>>,
    }

    #[derive(Clone, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub(crate) struct ReportInput {
        pub(crate) configuration: Options,
        pub(crate) content_hash: String,
        pub(crate) start_ts: i64,
        pub(crate) end_ts: i64,
        pub(crate) proven_optimal: bool,
        objective_value: i128,
        pub(crate) best: Value,
        pub(crate) optimality_proof: ProofInput,
    }

    #[derive(Clone, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub(crate) struct ProofInput {
        pub(crate) complete: bool,
        certificate: Seed,
        pub(super) exploration_frontier: Option<super::Frontier>,
    }

    #[derive(Clone, Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Seed {
        schema: u32,
        binding: String,
        terminal_rank: [String; 6],
        shifts: Vec<Choice>,
    }

    pub(super) fn rank_value(r: candidates::Rank) -> [String; 6] {
        [
            r.0.to_string(),
            r.1.to_string(),
            r.2.to_string(),
            r.3.to_string(),
            r.4.to_string(),
            r.5.to_string(),
        ]
    }

    impl Node {
        pub(super) fn certificate(&self, model: &Model<'_>, binding: &str) -> Value {
            json!({
                "schema": SCHEMA, "binding": binding,
                "terminalRank": rank_value(model.rank(self, true)), "shifts": self.witness.choices()
            })
        }
    }

    impl Frame {
        pub(super) fn evaluate(
            &self,
            model: &mut Model<'_>,
            choice: Choice,
            shift: Shift,
            budget: i64,
        ) -> Result<Option<Node>> {
            self.evaluate_with_opening(model, choice, shift, budget, None)
        }

        pub(super) fn evaluate_with_opening(
            &self,
            model: &mut Model<'_>,
            choice: Choice,
            shift: Shift,
            budget: i64,
            opening: Option<&mut dyn FnMut(&mut PlayerState) -> bool>,
        ) -> Result<Option<Node>> {
            model.delivery_floor = choice.delivery_floor;
            let mut opening_prefix = self.opening_action_prefix.borrow_mut();
            let reuse_prefix = opening.is_some().then_some(&mut *opening_prefix);
            let mut child = model.evaluate_with_opening(
                &self.node,
                &choice.actions,
                shift,
                budget,
                true,
                choice.orundum_active,
                opening,
                reuse_prefix,
            )?;
            if let Some(node) = child.as_mut() {
                node.witness.append(choice);
            }
            Ok(child)
        }

        // Membership is checked directly; the earlier seat permutations need not
        // be enumerated again just to reconstruct a feasible incumbent.
        pub(super) fn accepts(&self, choice: &Choice, pool: &[i64], cap: usize) -> bool {
            if !self.modes.contains(&choice.orundum_active)
                || !self.floors.contains(&choice.delivery_floor)
            {
                return false;
            }
            let mut actions = choice.actions.iter().peekable();
            for row in &self.choices {
                if actions.peek().is_some_and(|a| row.contains(a)) {
                    actions.next();
                }
            }
            let mut rooms: Vec<_> = self.rooms.iter().collect();
            rooms.sort_unstable_by(|a, b| a.id.cmp(&b.id));
            let mut used = BTreeSet::new();
            let mut count = 0;
            for r in rooms {
                let assigned = match actions.peek() {
                    Some(Action::Assign(slot, assigned)) if slot == &r.id => {
                        Some(assigned.as_slice())
                    }
                    _ => None,
                };
                if let Some(assigned) = assigned {
                    if assigned.len() != r.current.len()
                        || assigned
                            .iter()
                            .zip(&r.current)
                            .all(|(&new, &old)| new == pool[old])
                    {
                        return false;
                    }
                    count += 1;
                    if assigned
                        .iter()
                        .any(|&id| pool.binary_search(&id).is_err() || (id > 0 && !used.insert(id)))
                    {
                        return false;
                    }
                    actions.next();
                } else if r
                    .current
                    .iter()
                    .map(|&i| pool[i])
                    .any(|id| id > 0 && !used.insert(id))
                {
                    return false;
                }
            }
            count <= cap && actions.next().is_none()
        }
    }

    impl Seed {
        fn replay(
            &self,
            model: &mut Model<'_>,
            mut node: Node,
            pool: &[i64],
            shifts: &[Shift],
            budget: i64,
            cap: usize,
            binding: Option<&str>,
            deadline: Option<Instant>,
        ) -> Result<Node> {
            ensure!(
                self.schema == SCHEMA && binding.is_none_or(|key| self.binding == key),
                "proof input binding or schema mismatch"
            );
            ensure!(
                self.shifts.len() == shifts.len(),
                "proof shift count mismatch"
            );
            let last_visit = shifts.iter().rposition(|s| s.visit_at_end);
            for (depth, (&shift, step)) in shifts.iter().zip(&self.shifts).enumerate() {
                ensure!(
                    !expired(deadline),
                    "proof witness replay hit the soft time limit"
                );
                let terminal = depth + 1 == shifts.len() || last_visit == Some(depth);
                let frame = Frame::new(model, node, pool, shift, terminal)?;
                ensure!(
                    frame.accepts(step, pool, cap),
                    "proof choice outside the configured decision space at shift {}",
                    depth + 1
                );
                node = frame
                    .evaluate(model, step.clone(), shift, budget)?
                    .with_context(|| format!("proof choice rejected at shift {}", depth + 1))?;
            }
            ensure!(
                model
                    .targets(&node)
                    .iter()
                    .all(|(_, goal, got)| got >= goal),
                "proof witness violates terminal targets"
            );
            ensure!(
                binding.is_none() || self.terminal_rank == rank_value(model.rank(&node, true)),
                "proof terminal rank mismatch"
            );
            Ok(node)
        }
    }

    impl ReportInput {
        pub(super) fn seed_cache_key(&self) -> Result<Vec<u8>> {
            let s = &self.optimality_proof.certificate;
            Ok(serde_json::to_vec(&(
                self.content_hash.as_str(),
                self.start_ts,
                self.end_ts,
                s.schema,
                s.binding.as_str(),
                &s.terminal_rank,
                &s.shifts,
            ))?)
        }

        pub(super) fn replay_seed(
            &self,
            model: &mut Model<'_>,
            opening: &Node,
            pool: &[i64],
            shifts: &[Shift],
            budget: i64,
            cap: usize,
            binding: &str,
            deadline: Option<Instant>,
        ) -> Result<Node> {
            ensure!(
                self.content_hash == model.package.content_hash
                    && self.start_ts == shifts[0].start
                    && self.end_ts == shifts.last().unwrap().end,
                "proof package or calendar mismatch"
            );
            self.optimality_proof.certificate.replay(
                model,
                opening.fork(),
                pool,
                shifts,
                budget,
                cap,
                Some(binding),
                deadline,
            )
        }

        pub(super) fn replay_candidate(
            &self,
            model: &mut Model<'_>,
            opening: &Node,
            pool: &[i64],
            shifts: &[Shift],
            budget: i64,
            cap: usize,
            deadline: Option<Instant>,
        ) -> Result<Node> {
            ensure!(
                self.content_hash == model.package.content_hash
                    && self.start_ts == shifts[0].start
                    && self.end_ts == shifts.last().unwrap().end,
                "候选班表的内容包或时段不一致"
            );
            self.optimality_proof.certificate.replay(
                model,
                opening.fork(),
                pool,
                shifts,
                budget,
                cap,
                None,
                deadline,
            )
        }

        pub(super) fn verify_witness(
            &self,
            model: &mut Model<'_>,
            opening: &Node,
            pool: &[i64],
            shifts: &[Shift],
            budget: i64,
            cap: usize,
            binding: &str,
            deadline: Option<Instant>,
        ) -> Result<Node> {
            ensure!(
                self.proven_optimal && self.optimality_proof.complete,
                "report is not a complete optimality claim"
            );
            let node =
                self.replay_seed(model, opening, pool, shifts, budget, cap, binding, deadline)?;
            ensure!(
                self.objective_value == model.rank(&node, true).0,
                "proof objective value differs from its witness"
            );
            let expected = node.period_json(model.options.hours * 3600);
            let schedule_items = |value: &Value| {
                value.as_object().map(|items| {
                    items
                        .iter()
                        // These two rates are derived display-only floats. The integer
                        // totals and the entire ordered schedule must match exactly.
                        .filter(|(key, _)| !matches!(key.as_str(), "lmdPerDay" | "expPerDay"))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect::<serde_json::Map<String, Value>>()
                })
            };
            ensure!(
                schedule_items(&self.best) == schedule_items(&expected),
                "proof best schedule differs from its witness"
            );
            Ok(node)
        }
    }
}

mod journal {
    //! A witness-free continuation journal. It cannot authenticate past coverage.
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Seek, SeekFrom, Write},
        path::Path,
    };

    use anyhow::{ensure, Context, Result};
    use serde::Deserialize;

    use super::Frontier;

    const HEADER: &[u8] = b"dtnext/base-plan/exploration-journal/v1\n";
    const LIMIT: u64 = 32 * 1024 * 1024;

    pub(super) struct Journal(File);

    #[derive(Deserialize)]
    #[serde(
        tag = "kind",
        content = "data",
        rename_all = "snake_case",
        deny_unknown_fields
    )]
    pub(super) enum Entry {
        Pending(Frontier),
        Exhausted { binding: String, unpruned: bool },
    }

    fn last_complete(bytes: &[u8]) -> Result<Option<Entry>> {
        let message = "not a DTNext exploration journal";
        let mut parts = bytes.splitn(2, |&b| b == b'\n');
        let tag = parts.next().context(message)?;
        let body = parts.next().context(message)?;
        ensure!(
            tag.strip_suffix(b"\r").unwrap_or(tag) == &HEADER[..HEADER.len() - 1],
            "{message}"
        );
        // A process interrupted during append may leave an unterminated JSON
        // line. Subsequent records start on a new line; corrupt records never
        // give coverage credit, and the preceding valid cursor remains usable.
        Ok(body
            .split_inclusive(|&b| b == b'\n')
            .filter(|line| line.ends_with(b"\n"))
            .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
            .last())
    }

    impl Journal {
        pub(super) fn open(path: &Path) -> Result<(Self, Option<Entry>)> {
            let mut file = OpenOptions::new()
                .read(true)
                .append(true)
                .create(true)
                .open(path)
                .with_context(|| format!("open exploration journal {}", path.display()))?;
            let meta = file.metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= LIMIT,
                "exploration journal must be a regular file of at most 32 MiB"
            );
            if meta.len() == 0 {
                file.write_all(HEADER)?;
                file.sync_data()?;
                return Ok((Self(file), None));
            }
            let mut bytes = Vec::new();
            file.seek(SeekFrom::Start(0))?;
            (&mut file).take(LIMIT + 1).read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() as u64 <= LIMIT,
                "exploration journal exceeds 32 MiB"
            );
            let saved = last_complete(&bytes)?;
            Ok((Self(file), saved))
        }

        pub(super) fn append_pending(&mut self, frontier: &Frontier) -> Result<()> {
            self.append(serde_json::json!({"kind":"pending","data":frontier}))
        }

        pub(super) fn append_exhausted(&mut self, binding: &str, unpruned: bool) -> Result<()> {
            self.append(serde_json::json!({
                "kind":"exhausted","data":{"binding":binding,"unpruned":unpruned}
            }))
        }

        fn append(&mut self, value: serde_json::Value) -> Result<()> {
            let json = serde_json::to_vec(&value)?;
            let mut row = Vec::with_capacity(json.len() + 2);
            row.push(b'\n');
            row.extend(json);
            row.push(b'\n');
            ensure!(
                self.0.metadata()?.len().saturating_add(row.len() as u64) <= LIMIT,
                "exploration journal is full; retain the latest complete record",
            );
            self.0.write_all(&row)?;
            self.0.sync_data()?;
            Ok(())
        }
    }
}
