use dtnext_rules_core::medal::edition_params;
use dtnext_rules_core::mission::activity_group;
use super::*;

impl<'a> Editions<'a> {
    pub(crate) fn load(pkg: &'a Package, now: i64) -> Self {
        Self {
            pkg,
            now,
            wolumonde: crate::act11d0::edition_at(pkg, now, true),
            casimir_open: activity::act13d5::edition_at(pkg, now, true).is_some(),
            ideal_city: crate::act20side::reward_id(pkg, now),
            act19side: crate::act19side::edition_at(pkg, now, true),
            siracusano: crate::act21side::edition_at(pkg, now, true),
            lone_trail: activity::act25side::edition_at(pkg, now, true),
            volcano: crate::act27side::reward_edition(pkg, now),
            tuning: crate::activities::missions::act29side_reward_edition(pkg, now),
            firework_open: activity::act38side::edition_at(pkg, now, true).is_some(),
            gunsmith_open: activity::act42side::edition_at(pkg, now, true).is_some(),
            ruin_open: activity::act44side::active_id(pkg, now, true).is_some(),
            snow: activity::act46side::edition_at(pkg, now, true),
        }
    }

    pub(crate) fn shares_stage_progress(&self, stages: &str) -> bool {
        stages.starts_with("act29side_")
            || (stages.starts_with("act19side_") && self.act19side == Some(crate::act19side::RERUN))
            || (stages.starts_with("act38side_") && self.firework_open)
            || (stages.starts_with("act46side_") && self.snow == Some(activity::act46side::RERUN))
    }

    pub(crate) fn select(
        &self,
        state: &mut PlayerState,
        def: &MedalDef,
        claimed: &HashSet<String>,
        baselines: &HashMap<&str, i64>,
        consumption: &activity_consumption::Targets,
    ) -> Option<Selection> {
        use MedalActivity::*;
        let (pkg, now) = (self.pkg, self.now);
        if def.template == "ActivityCoinCost" {
            return consumption.get(def)?.evaluate(pkg, state, baselines, now).map(Selection::Computed);
        }
        // 未开放时跳过整枚勋章，首开没有覆盖参数时仍按表内模板回算。
        let edition = match def.activity {
            Casimir if !self.casimir_open => return None,
            LoneTrail if self.lone_trail.is_none() => return None,
            Firework if !self.firework_open => return None,
            Gunsmith if !self.gunsmith_open => return None,
            Ruin if !self.ruin_open => return None,
            Snow if self.snow.is_none() => return None,
            Wolumonde => self.wolumonde?,
            IdealCity => self.ideal_city?,
            Act19side => {
                let edition = self.act19side?;
                if !crate::act19side::entered(state) {
                    return None;
                }
                edition
            }
            Siracusano => self.siracusano?,
            Volcano => self.volcano?,
            Tuning => self.tuning?,
            Dossoles => return dossoles_selection(state, pkg, now, def, claimed),
            _ => return Some(Selection::Table),
        };
        Some(original_params(pkg, edition, def).map_or(Selection::Table, Selection::Override))
    }
}

fn dossoles_selection(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    def: &MedalDef,
    claimed: &HashSet<String>,
) -> Option<Selection> {
    let edition = crate::act12side::medal_edition(pkg, now)?;
    let medal_id = def.id.as_str();
    match medal_id {
        "medal_activity_12side_03" | "medal_activity_12side_04"
        | "medal_activity_12side_11" | "medal_activity_12side_12" => {
            let (progress, target) = crate::act12side::medal_progress(
                state, pkg, edition, medal_id, &def.params, claimed,
            )?;
            Some(Selection::Computed(Derived::Progress { progress, target }))
        }
        "medal_activity_12side_06" | "medal_activity_12side_07" | "medal_activity_12side_08"
        | "medal_activity_12side_09" | "medal_activity_12side_10"
            if crate::act12side::active_id(pkg, now).is_none() => None,
        _ => Some(Selection::Table),
    }
}

fn original_params(pkg: &Package, edition: &str, def: &MedalDef) -> Option<Vec<String>> {
    use crate::{act11d0, act19side, act20side, act21side, act27side, act29side};
    let replace_missions = |from: &str, to: &str| {
        let mut params = def.params.clone();
        let missions = params.first_mut()?;
        *missions = missions.replace(from, to);
        Some(params)
    };
    match (edition, def.id.as_str()) {
        (act11d0::ORIGINAL, "medal_activity_11d0_10" | "medal_activity_11d0_11") => {
            replace_missions("5sreActivity_", "11D0Activity_")
        }
        (act21side::ORIGINAL, "medal_activity_21side_05") => {
            replace_missions("21sreActivity_", "21sideActivity_")
        }
        (act21side::ORIGINAL, "medal_activity_21side_03") => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = edition_params::reward_deadline(pkg, edition)?;
            Some(params)
        }
        (act19side::ORIGINAL, "medal_activity_19side_03")
        | (act20side::ORIGINAL, "medal_activity_20side_02")
        | (act27side::ORIGINAL, "medal_activity_27side_02")
        | (act29side::ORIGINAL, "medal_activity_29side_02") => {
            Some(vec![def.params.first()?.clone(), edition_params::reward_deadline(pkg, edition)?])
        }
        (act19side::ORIGINAL, "medal_activity_19side_05")
        | (act20side::ORIGINAL, "medal_activity_20side_04")
        | (act27side::ORIGINAL, "medal_activity_27side_04")
        | (act29side::ORIGINAL, "medal_activity_29side_05") => {
            let group = activity_group(pkg, edition)?;
            let target = if edition == act20side::ORIGINAL { 50 } else { group.mission_ids.len() };
            Some(vec![group.mission_ids.join(";"), target.to_string()])
        }
        (act29side::ORIGINAL, "medal_activity_29side_06") => Some(vec![edition.into(), "20".into()]),
        (act29side::ORIGINAL, "medal_activity_29side_10" | "medal_activity_29side_105") => {
            Some(vec![edition.into(), def.params.get(1)?.clone()])
        }
        _ => None,
    }
}
