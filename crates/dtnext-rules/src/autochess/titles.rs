use std::cmp::Reverse;

use serde_json::Value;

const TITLE_IDS: [&str; 6] = [
    "comment_1",
    "comment_2",
    "comment_3",
    "comment_4",
    "comment_5",
    "comment_6",
];

#[derive(Clone, Copy)]
pub(super) struct Candidate {
    pub boss_damage: u64,
    pub active_layers: u64,
    pub lp_lost: u64,
    pub promotions: u64,
    pub equipment_uses: u64,
    pub funds_spent: u64,
    pub cleared: bool,
}

impl Candidate {
    fn scores(self) -> [Option<u64>; 6] {
        [
            positive(self.boss_damage).filter(|_| self.cleared),
            positive(self.active_layers),
            self.cleared.then_some(u64::MAX - self.lp_lost),
            positive(self.promotions),
            positive(self.equipment_uses),
            positive(self.funds_spent),
        ]
    }
}

fn positive(value: u64) -> Option<u64> {
    (value > 0).then_some(value)
}

pub(super) fn award(catalogue: &Value, seats: &[Option<Candidate>]) -> Vec<Option<&'static str>> {
    let scores: Vec<_> = seats
        .iter()
        .map(|candidate| candidate.map(Candidate::scores))
        .collect();
    let mut ranked = Vec::new();
    for (category, &id) in TITLE_IDS.iter().enumerate() {
        if catalogue[id]["id"].as_str() != Some(id) {
            continue;
        }
        let mut standings: Vec<_> = scores
            .iter()
            .enumerate()
            .filter_map(|(seat, scores)| Some((Reverse(scores.as_ref()?[category]?), seat)))
            .collect();
        standings.sort_unstable();
        let mut previous = None;
        let mut rank = 0;
        for (position, (score, seat)) in standings.into_iter().enumerate() {
            if previous != Some(score) {
                rank = position;
                previous = Some(score);
            }
            ranked.push((rank, category, seat));
        }
    }
    ranked.sort_unstable();
    let mut awards = vec![None; seats.len()];
    let mut awarded = [false; TITLE_IDS.len()];
    for (_, category, seat) in ranked {
        if !awarded[category] && awards[seat].is_none() {
            awarded[category] = true;
            awards[seat] = Some(TITLE_IDS[category]);
        }
    }
    awards
}
