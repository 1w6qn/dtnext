use super::super::{add_hp, add_property_i64};
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) struct Damage {
    pub shield: i64,
    pub hp: i64,
}

impl From<(i64, i64)> for Damage {
    fn from((shield, hp): (i64, i64)) -> Self {
        Self { shield, hp }
    }
}

impl Damage {
    pub(super) fn add(&mut self, (shield, hp): (i64, i64)) {
        self.shield = self.shield.saturating_add(shield);
        self.hp = self.hp.saturating_add(hp);
    }

    pub(super) fn apply(self, player: &mut Value) {
        add_property_i64(player, "shield", -self.shield);
        add_hp(player, "current", -self.hp);
    }

    pub(super) fn pair(self) -> (i64, i64) {
        (self.shield, self.hp)
    }
}

/// The report's leftHp combines the two permanent pools. A theme may add
/// extra loss or supply an authored per-enemy fallback; splitting always
/// spends shields first and caps damage at the actual pre-hit balance.
pub(super) struct Life {
    hp: i64,
    shield: i64,
}

impl Life {
    pub(super) fn before(player: &Value) -> Self {
        Self {
            hp: player["property"]["hp"]["current"].i64_or_zero().max(0),
            shield: player["property"]["shield"].i64_or_zero().max(0),
        }
    }

    pub(super) fn missing(&self, hp_left: i64) -> i64 {
        self.hp
            .saturating_add(self.shield)
            .saturating_sub(hp_left)
            .max(0)
    }

    pub(super) fn split(&self, loss: i64) -> Damage {
        let loss = loss.max(0);
        Damage {
            shield: loss.min(self.shield),
            hp: loss.saturating_sub(self.shield).clamp(0, self.hp),
        }
    }

    pub(super) fn survives(&self, damage: Damage) -> bool {
        self.hp > damage.hp
    }
}
