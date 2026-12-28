use std::collections::{BTreeMap, HashMap};

use dtnext_rules_core::character::GAME_DATA_TABLE;

use super::{
    parse_percent_values, room_product_family, ControlSkills, GroupMaxima, CONTROL_MOOD_COST_PREFIX,
};
use crate::building_skills::{buff_group_key, ActiveBuff};

#[derive(Default)]
pub(super) struct Production {
    speeds: HashMap<&'static str, f64>,
    pub(super) hire_threshold_bonus: Option<(f64, f64)>,
    pub(super) extra_power_facilities: i64,
    pub(super) abyssal_manufacture: Option<(f64, f64)>,
}

impl Production {
    pub(super) fn speed(&self, room: &str) -> f64 {
        self.speeds.get(room).copied().unwrap_or(0.0)
    }

    fn record_abyssal(&mut self, skills: &ControlSkills<'_>, desc: &str) {
        let Some(term) = desc
            .split_once("<$cc.c.abyssal2_")
            .and_then(|(_, tail)| tail.split_once('>'))
            .map(|(code, _)| format!("cc.c.abyssal2_{code}"))
            .and_then(|term| {
                skills
                    .package
                    .record(GAME_DATA_TABLE, "TermDescriptionDict", &term)
            })
            .and_then(|record| record.str("Description"))
        else {
            return;
        };
        if let [per, cap, ..] = parse_percent_values(term).as_slice() {
            if self
                .abyssal_manufacture
                .is_none_or(|(previous, _)| *per > previous)
            {
                self.abyssal_manufacture = Some((*per, *cap));
            }
        }
    }

    fn record_hire(&mut self, desc: &str) {
        if let [threshold, bonus, ..] = parse_percent_values(desc).as_slice() {
            if self
                .hire_threshold_bonus
                .is_none_or(|(_, previous)| *bonus > previous)
            {
                self.hire_threshold_bonus = Some((*threshold, *bonus));
            }
        }
    }

    fn record_power(&mut self, skills: &ControlSkills<'_>, desc: &str) {
        let extra = crate::room_speed::control_power_bonus(desc, |name| {
            skills.room_has_operator("POWER", name)
        });
        self.extra_power_facilities = self.extra_power_facilities.max(extra);
    }
}

impl ControlSkills<'_> {
    pub(super) fn production(
        &self,
        active: &HashMap<i64, Vec<ActiveBuff>>,
        local_trade_threshold: bool,
    ) -> Production {
        let mut best = BTreeMap::<&'static str, GroupMaxima<'_>>::new();
        let mut exclusive = BTreeMap::<(&'static str, i64), f64>::new();
        let mut production = Production::default();
        for (holder, _) in self.members {
            for buff in active.get(holder).into_iter().flatten() {
                let id = buff.buff_id.as_str();
                if id.starts_with(CONTROL_MOOD_COST_PREFIX) {
                    continue;
                }
                if self.current_scope && room_product_family(buff, local_trade_threshold).is_some()
                {
                    continue;
                }
                let desc = buff.description.as_str();
                if self.current_scope && id.starts_with("control_mp_aegir2") {
                    production.record_abyssal(self, desc);
                } else if self.current_scope && buff_group_key(id) == "control_hire_spd" {
                    production.record_hire(desc);
                } else if self.current_scope && id.starts_with("control_pow_bot") {
                    production.record_power(self, desc);
                } else if let Some((target, value)) = self.coefficient(buff, *holder) {
                    if desc.contains("同种效果取最高") {
                        // 同一持有者的条件追加先与基础值合并，再与其他持有者比较。
                        *exclusive.entry((target, *holder)).or_default() += value;
                    } else {
                        let target = if buff.family().is("control_meeting&ord") {
                            "MEETING_SPECIAL"
                        } else {
                            target
                        };
                        best.entry(target).or_default().record(buff_group_key(id), value);
                    }
                }
            }
        }
        for ((target, _), value) in exclusive {
            best.entry(target).or_default().record(target, value);
        }
        for (target, groups) in best {
            production.speeds.insert(target, groups.total());
        }
        production
    }
}
