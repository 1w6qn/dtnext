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
            ensure!(self.is_fixed_vector(radices) && tail.tail.is_none(),
                "a nested proof cell must fix the complete first frame and has only one tail");
        }
        let depth = self.prefix.len();
        ensure!(!radices.is_empty() && !radices.contains(&0) && depth <= radices.len()
            && self.prefix.iter().zip(radices).all(|(digit, radix)| digit < radix),
            "invalid root proof cell prefix outside the canonical frame");
        let mut lower = self.prefix.clone();
        let upper = if let Some([lo, hi]) = self.next_digit {
            ensure!(depth < radices.len() && lo < hi && hi <= radices[depth],
                "invalid root proof cell next-digit range");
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
            ensure!(depth > 0, "fixed root proof cell requires a nonempty prefix");
            successor_prefix(&self.prefix, radices)
        };
        lower.resize(radices.len(), 0);
        Ok(CellBounds { fixed_prefix_len: depth, lower, upper })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_matches_exhaustive_digits_even_when_end_carries() {
        let r = [2, 1, 3];
        for prefix in [vec![], vec![0], vec![1], vec![0, 0], vec![1, 0]] {
            let depth = prefix.len();
            for lo in 0..r[depth] {
                for hi in lo + 1..=r[depth] {
                    let cell = RootCell { prefix: prefix.clone(), next_digit: Some([lo, hi]), tail: None };
                    let bounds = cell.compile(&r).unwrap();
                    for first in 0..2 {
                        for last in 0..3 {
                            let digits = [first, 0, last];
                            assert_eq!(bounds.contains(&digits),
                                digits.starts_with(&prefix) && (lo..hi).contains(&digits[depth]));
                        }
                    }
                }
            }
        }
        let end = RootCell { prefix: vec![1, 0], next_digit: Some([1, 3]), tail: None }.compile(&r).unwrap();
        assert!(end.upper.is_none());
        assert_eq!(end.lower, [1, 0, 1]);
    }

    #[test]
    fn upper_bound_can_carry_over_a_radix_one_axis() {
        let bounds = RootCell { prefix: vec![0, 0], next_digit: Some([2, 3]), tail: None }.compile(&[2, 1, 3]).unwrap();
        assert!(bounds.contains(&[0, 0, 2]));
        assert!(!bounds.contains(&[1, 0, 0]));
        assert_eq!(bounds.upper, Some(vec![1, 0, 0]));
    }
}
