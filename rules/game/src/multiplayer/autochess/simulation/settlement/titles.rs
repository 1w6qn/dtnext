use std::cmp::Reverse;
use std::collections::BTreeSet;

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
pub(in super::super::super) struct Candidate {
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

pub(in super::super::super) fn award(catalogue: &Value, seats: &[Option<Candidate>]) -> Vec<Option<&'static str>> {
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

#[derive(Default)]
pub(in super::super::super) struct RegulationCandidate {
    pub active_layers: u64,
    pub balanced_bonds: bool,
    pub help_kills: u64,
    pub equipment_obtained: u64,
    pub equipped_elite_items: usize,
    pub funds_spent: u64,
    pub funds_lost: u64,
    pub promotions: u64,
    pub elite_lineup: bool,
    pub boss_damage: u64,
    pub boss_max_hp: u64,
    pub lifesavers: BTreeSet<usize>,
}

pub(in super::super::super) fn award_regulation<'a>(
    catalogue: &'a Value,
    seats: &[Option<RegulationCandidate>],
) -> Vec<Vec<&'a str>> {
    let total_layers = seats.iter().flatten().map(|seat| seat.active_layers).sum();
    let damage_tier = |seat: &RegulationCandidate| {
        rank(percentage(seat.boss_damage, seat.boss_max_hp), 20, 35)
    };
    let supported_leaders: BTreeSet<_> = seats.iter().flatten()
        .filter(|seat| damage_tier(seat).and_then(|tier| regulation_title(catalogue, "DAMAGE", tier)).is_some())
        .flat_map(|seat| seat.lifesavers.iter().copied())
        .collect();
    let best_helper = seats
        .iter()
        .enumerate()
        .filter_map(|(index, seat)| Some((seat.as_ref()?.help_kills, Reverse(index))))
        .max()
        .filter(|(kills, _)| *kills > 0)
        .map(|(_, Reverse(index))| index);

    seats
        .iter()
        .enumerate()
        .map(|(index, seat)| {
            let Some(seat) = seat else { return Vec::new() };
            // The catalogue names the tiers. Normal-tier thresholds are local.
            let tiers = [
                (
                    "BOND",
                    rank(percentage(seat.active_layers, total_layers), 20, 35),
                    seat.balanced_bonds,
                    false,
                ),
                (
                    "KILL",
                    rank(seat.help_kills, 5, 15),
                    best_helper == Some(index),
                    false,
                ),
                (
                    "EQUIP",
                    rank(seat.equipment_obtained, 8, 16),
                    (3..=5).contains(&seat.equipped_elite_items),
                    true,
                ),
                (
                    "COIN",
                    rank(seat.funds_spent, 60, 100),
                    seat.funds_lost >= 3,
                    false,
                ),
                ("CHAR", rank(seat.promotions, 3, 6), seat.elite_lineup, true),
                (
                    "DAMAGE",
                    damage_tier(seat),
                    supported_leaders.contains(&index),
                    false,
                ),
            ];
            let mut awards = Vec::new();
            for (category, tier, special, requires_no_tier) in tiers {
                if let Some(id) =
                    tier.and_then(|value| regulation_title(catalogue, category, value))
                {
                    awards.push(id);
                }
                if special && (!requires_no_tier || tier.is_none()) {
                    if let Some(id) = regulation_title(catalogue, category, 0) {
                        awards.push(id);
                    }
                }
            }
            awards
        })
        .collect()
}

fn rank(value: u64, first: u64, second: u64) -> Option<u8> {
    if value >= second {
        Some(2)
    } else if value >= first {
        Some(1)
    } else {
        None
    }
}

fn percentage(value: u64, total: u64) -> u64 {
    u128::from(value.min(total))
        .saturating_mul(100)
        .checked_div(u128::from(total))
        .unwrap_or(0) as u64
}

fn regulation_title<'a>(catalogue: &'a Value, category: &str, rank: u8) -> Option<&'a str> {
    catalogue.as_object()?.iter().find_map(|(id, row)| {
        (row["id"] == id.as_str()
            && row["type"] == category
            && row["rank"].as_u64() == Some(u64::from(rank))
            && row["point"].as_u64() == Some(u64::from(rank != 0)))
        .then_some(id.as_str())
    })
}
