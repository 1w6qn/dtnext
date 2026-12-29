use super::*;

/// This typed outcome is only constructed after a freshly visited cell has
/// ruled out every feasible terminal. A timeout or resume never returns it.
#[derive(Debug)]
pub(crate) struct EmptyCell {
    pub(crate) version: u32,
    pub(crate) binding: String,
    pub(crate) scope: RootCell,
    pub(crate) radices: Vec<usize>,
    pub(crate) tail_radices: Option<Vec<usize>>,
    pub(crate) evaluated: usize,
    pub(crate) first_boundary: FirstTurnBoundary,
    pub(crate) prunes: Prunes,
}

impl std::fmt::Display for EmptyCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "root proof cell is infeasible after {} evaluations",
            self.evaluated
        )
    }
}

impl std::error::Error for EmptyCell {}

impl EmptyCell {
    pub(crate) fn report(&self) -> Value {
        let mut report = json!({"kind": "infeasible_root_proof_cell", "provenOptimal": false,
            "optimalityProof": {"complete": false, "primaryObjectiveProven": false,
                "termination": "cell_exhausted", "evaluated": self.evaluated, "firstTurnBoundary":self.first_boundary}});
        let proof = &mut report["optimalityProof"];
        self.prunes.write(proof);
        proof["rootCell"] = json!({"version": self.version, "binding": self.binding, "prefix": self.scope.prefix,
            "nextDigit": self.scope.next_digit, "tail": self.scope.tail, "radices": self.radices,
            "tailRadices": self.tail_radices, "complete": true, "infeasible": true});
        report
    }
}

#[derive(Debug)]
pub(crate) struct UnfinishedCell {
    pub(crate) version: u32,
    pub(crate) binding: String,
    pub(crate) scope: RootCell,
    pub(crate) radices: Vec<usize>,
    pub(crate) tail_radices: Option<Vec<usize>>,
    pub(crate) evaluated: usize,
    pub(crate) first_boundary: FirstTurnBoundary,
    pub(crate) prunes: Prunes,
    pub(crate) cutoff: &'static str,
    pub(crate) next_unresolved: Option<Vec<usize>>,
}

impl std::fmt::Display for UnfinishedCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "proof stopped at the {} limit after {} cell evaluations; feasibility unknown",
            self.cutoff, self.evaluated
        )
    }
}

impl std::error::Error for UnfinishedCell {}
