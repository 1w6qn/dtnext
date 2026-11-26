use serde::{Deserialize, Serialize};

/// V3_1 supplies the bonus-round templates but leaves the entry thresholds server-side.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HiddenBossGate {
    pub solo_min_active_bond_layers: Option<u32>,
    pub solo_min_remaining_hp: Option<u32>,
    pub multi_min_active_bond_layers: Option<u32>,
    pub multi_min_remaining_hp: Option<u32>,
}

impl HiddenBossGate {
    /// Check the configured thresholds after an ordinary leader victory with a bonus round available.
    pub fn eligible(&self, multiplayer: bool, active_bond_layers: i64, remaining_hp: i64) -> bool {
        let (layers, hp) = if multiplayer {
            (
                self.multi_min_active_bond_layers,
                self.multi_min_remaining_hp,
            )
        } else {
            (self.solo_min_active_bond_layers, self.solo_min_remaining_hp)
        };
        match (layers, hp) {
            (Some(layers), Some(hp)) => {
                remaining_hp > 0
                    && remaining_hp >= i64::from(hp)
                    && active_bond_layers >= i64::from(layers)
            }
            _ => false,
        }
    }
}
