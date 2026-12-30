use super::Field;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Reed {
    pub(crate) tile: &'static str,
    initial_mode: Option<u8>,
    // 保留原始秒数，开局状态不能推导出后续点燃、熄灭和伤害的生效帧。
    pub(crate) ignite_duration: Option<f32>,
    pub(crate) extinct_duration: Option<f32>,
    pub(crate) cooldown_duration: Option<f32>,
    pub(crate) damage: Option<f32>,
    pub(crate) ep_damage: Option<f32>,
}

impl Reed {
    pub(crate) fn key(key: &str) -> Option<&'static str> {
        ["tile_reed", "tile_reedw", "tile_reedf"]
            .into_iter()
            .find(|&name| name == key)
    }

    pub(super) fn read(
        tile: &'static str,
        fields: Option<&[Field<'_>]>,
        warnings: &mut BTreeSet<String>,
    ) -> Self {
        // 同版三个预制体的 _modeIndex 均为 0。槽 2 也挂 extinct，但另有火焰特效，
        // 未确认其作为初始状态时是否提供迷彩。
        let mut reed = Self {
            tile,
            initial_mode: Some(0),
            ignite_duration: None,
            extinct_duration: None,
            cooldown_duration: None,
            damage: None,
            ep_damage: None,
        };
        warnings.insert(format!(
            "terrain:{tile}:initial_mode_only:ignition_spread_extinguishing_and_cooldown_not_simulated"
        ));
        warnings.insert(format!(
            "terrain:{tile}:fire_arts_and_burn_damage_not_simulated"
        ));
        let Some(fields) = fields else {
            reed.invalidate_mode();
            warnings.insert(format!("terrain:{tile}:unresolved_parameters:unreadable"));
            return reed;
        };
        let mut previous = None;
        for &(name, amount) in fields {
            if previous == Some(name) || !amount.is_some_and(|v| reed.apply(name, v, false)) {
                if name == "mode" {
                    reed.invalidate_mode();
                }
                warnings.insert(format!("terrain:{tile}:unresolved_parameters:{name}"));
            }
            previous = Some(name);
        }
        reed
    }

    pub(crate) fn camouflage(&self) -> bool {
        self.initial_mode == Some(0)
    }

    pub(crate) fn invalidate_mode(&mut self) {
        self.initial_mode = None;
    }

    pub(crate) fn apply(&mut self, key: &str, value: f32, add: bool) -> bool {
        if key == "mode" {
            let mode = if add {
                let Some(initial) = self.initial_mode else {
                    return false;
                };
                f32::from(initial) + value
            } else {
                value
            };
            if mode != 0. && mode != 1. {
                return false;
            }
            self.initial_mode = Some(mode as u8);
            return true;
        }
        if add || value < 0. {
            return false;
        }
        match key {
            "ignite_duration" => self.ignite_duration = Some(value),
            "extinct_duration" => self.extinct_duration = Some(value),
            "cooldown_duration" => self.cooldown_duration = Some(value),
            "damage" => self.damage = Some(value),
            "ep_damage" => self.ep_damage = Some(value),
            _ => return false,
        }
        true
    }
}
