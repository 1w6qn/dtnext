//! Incremental beam retention for a single objective or the final constrained round.
use super::{Model, Node};
use anyhow::{Result, bail, ensure};
use std::cmp::Reverse;

type Rank = (i128, i64, i64, i64, i128, i64, i128);
type ClosestRank = (usize, i64, i64, i64, i64, Reverse<Rank>);
impl Model<'_> {
    pub(super) fn targets(&self, node: &Node) -> [(&'static str, i64, i64); 4] {
        let options = self.options;
        [
            (
                "orundum",
                options.orundum.as_ref().map_or(0, |o| o.min),
                node.orundum,
            ),
            ("net LMD", options.min_lmd, node.lmd),
            ("EXP", options.min_exp, node.exp),
            (
                "ending gold bars",
                options.end_gold_reserve.unwrap_or(0),
                node.bars,
            ),
        ]
    }
}

pub(super) struct Candidates {
    nodes: Vec<Node>,
    seen_feasible: bool,
    closest: Option<(ClosestRank, [(&'static str, i64, i64); 4])>,
}
impl Candidates {
    pub(super) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            seen_feasible: false,
            closest: None,
        }
    }
    // Baseline fallback depends on feasible evaluations, not final-target filtering.
    pub(super) fn is_empty(&self) -> bool {
        !self.seen_feasible
    }

    pub(super) fn push(&mut self, node: Node, model: &Model<'_>, terminal: bool) {
        self.seen_feasible = true;
        let options = model.options;
        if terminal {
            let gaps = model.targets(&node);
            if !gaps.iter().all(|(_, target, got)| got >= target) {
                let missing = gaps.iter().filter(|(_, target, got)| got < target).count();
                let [jade, lmd, exp, bars] =
                    gaps.map(|(_, target, got)| target.saturating_sub(got).max(0));
                let rank = (
                    missing,
                    jade,
                    lmd,
                    exp,
                    bars,
                    Reverse(model.rank(&node, true)),
                );
                if self.closest.as_ref().is_none_or(|(old, _)| rank < *old) {
                    self.closest = Some((rank, gaps));
                }
                return;
            }
        }
        // Intermediate orundum rounds select three overlapping fronts after global
        // action-history deduplication. Do not replace that policy with one top-K.
        if options.orundum.is_some() && !terminal {
            self.nodes.push(node);
            return;
        }
        let rank = model.rank(&node, terminal);
        if let Some(index) = self
            .nodes
            .iter()
            .position(|old| old.steps.same_actions(&node.steps))
        {
            if model.rank(&self.nodes[index], terminal) >= rank {
                return;
            }
            self.nodes.remove(index);
        }
        // Insert after equal ranks to preserve the previous stable-sort tie order.
        let at = self
            .nodes
            .partition_point(|old| model.rank(old, terminal) >= rank);
        if at < options.beam {
            self.nodes.insert(at, node);
            self.nodes.truncate(options.beam);
        }
    }

    pub(super) fn finish(self, shift: usize) -> Result<Vec<Node>> {
        ensure!(
            self.seen_feasible,
            "no feasible plan found at shift {shift}: no candidate satisfies the operating constraints (including any material budget); check the configuration or increase search width"
        );
        if self.nodes.is_empty() {
            let (_, gaps) = self
                .closest
                .expect("feasible candidates failed final targets");
            let deficits = gaps
                .into_iter()
                .filter(|(_, target, got)| got < target)
                .map(|(name, target, got)| {
                    format!(
                        "{name} {got}/{target} (short by {})",
                        target.saturating_sub(got)
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            bail!(
                "no feasible plan found at shift {shift}; closest sampled candidate: {deficits}. This does not prove infeasibility"
            );
        }
        Ok(self.nodes)
    }
}
