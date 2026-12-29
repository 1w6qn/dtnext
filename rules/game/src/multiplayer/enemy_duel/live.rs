use serde::Serialize;

use super::{Mode, ModeKind};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Wager {
    pub side: u8,
    pub all_in: bool,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceCount {
    pub skip: u8,
    pub normal: u8,
    pub all_in: u8,
}

#[derive(Clone, Copy, Default)]
pub struct RoundScore {
    pub old: u32,
    pub new: u32,
    pub bet: u8,
    pub result: u8,
}

pub struct Standing {
    pub funds: u32,
    pub shield: u8,
    pub streak: u8,
    pub best_streak: u8,
    pub correct: u8,
    pub rounds: u8,
    pub survived: u8,
    pub choices: ChoiceCount,
    pub last: RoundScore,
}

impl Standing {
    pub fn new(mode: &Mode) -> Self {
        let stand = mode.kind == ModeKind::Stand;
        Self {
            funds: if stand { 1 } else { mode.start_score as u32 },
            shield: if stand && mode.shield_rounds > 0 {
                2
            } else {
                0
            },
            streak: 0,
            best_streak: 0,
            correct: 0,
            rounds: 0,
            survived: 0,
            choices: ChoiceCount::default(),
            last: RoundScore::default(),
        }
    }

    pub fn validate_bet(&self, mode: &Mode, round: u8, wager: Wager) -> Option<Wager> {
        if self.funds == 0 || i64::from(round) >= mode.max_rounds {
            return None;
        }
        let index = usize::from(round);
        if mode.kind == ModeKind::Stand {
            return (matches!(wager.side, 1 | 2) && !wager.all_in).then_some(wager);
        }
        let allowed_skip = mode.can_skip.get(index).copied().unwrap_or(false);
        if matches!(wager.side, 0 | 3) {
            return (allowed_skip && !wager.all_in).then_some(Wager {
                side: 3,
                all_in: false,
            });
        }
        if !matches!(wager.side, 1 | 2) {
            return None;
        }
        let forced = self.funds < wager_cost(mode, round);
        let allowed_all_in = mode.can_all_in.get(index).copied().unwrap_or(false);
        if wager.all_in && !allowed_all_in && !forced {
            return None;
        }
        Some(Wager {
            side: wager.side,
            all_in: wager.all_in || forced,
        })
    }

    pub fn enter_round(&mut self, mode: &Mode, round: u8) {
        if self.shield == 1 || i64::from(round) >= mode.shield_rounds {
            self.shield = 0;
        }
    }

    pub fn settle(&mut self, mode: &Mode, round: u8, result: u8, wager: Wager) {
        self.last = RoundScore {
            old: self.funds,
            new: self.funds,
            bet: wager.side,
            result,
        };
        if self.funds == 0 || result == 0 {
            return;
        }
        self.rounds += 1;
        let picked = matches!(wager.side, 1 | 2);
        let won = picked && wager.side & result != 0;
        if won {
            self.correct += 1;
            self.streak += 1;
            self.best_streak = self.best_streak.max(self.streak);
        } else {
            self.streak = 0;
        }
        if mode.kind == ModeKind::Stand {
            self.enter_round(mode, round);
            if !won && self.shield == 2 {
                self.shield = 1;
            } else if !won {
                self.funds = 0;
            }
            self.choices.normal += 1;
        } else if !picked {
            self.choices.skip += 1;
        } else {
            if wager.all_in {
                self.choices.all_in += 1;
            } else {
                self.choices.normal += 1;
            }
            let cost = wager_cost(mode, round);
            if won {
                let multiplier = if wager.all_in {
                    mode.all_in_multiplier
                } else {
                    mode.normal_multiplier
                };
                self.funds = self
                    .funds
                    .saturating_add(cost.saturating_mul(multiplier as u32))
                    .min(mode.max_score as u32);
            } else {
                self.funds = if wager.all_in {
                    0
                } else {
                    self.funds.saturating_sub(cost)
                };
            }
        }
        if self.funds > 0 {
            self.survived += 1;
        }
        self.last.new = self.funds;
    }

    pub fn score(&self, kind: ModeKind) -> u32 {
        match kind {
            ModeKind::Operation => self.funds,
            ModeKind::Stand => u32::from(self.correct),
        }
    }
}

fn wager_cost(mode: &Mode, round: u8) -> u32 {
    mode.bet_scores
        .get(usize::from(round))
        .copied()
        .unwrap_or_default() as u32
}
