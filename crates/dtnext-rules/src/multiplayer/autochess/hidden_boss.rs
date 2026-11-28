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
    pub(super) fn regulation_default() -> Self {
        Self {
            solo_min_active_bond_layers: Some(1200),
            solo_min_remaining_hp: Some(1),
            multi_min_active_bond_layers: Some(1200),
            multi_min_remaining_hp: Some(1),
        }
    }

    pub(super) fn historical(activity: &str) -> Self {
        // 阈值来自 PRTS 的盟约上下半期记录，对应第 14 回合领袖获胜之后。
        let (solo, multi) = if activity == "act2autochess" {
            (351, 1201)
        } else {
            (301, 1001)
        };
        Self {
            solo_min_active_bond_layers: Some(solo),
            solo_min_remaining_hp: Some(2),
            multi_min_active_bond_layers: Some(multi),
            multi_min_remaining_hp: Some(2),
        }
    }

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
