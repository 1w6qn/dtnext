//! 活动期次、首开参数与勋章表的模板选择。

use dtnext_rules_core::medal::edition_params;
use dtnext_rules_core::mission::activity_group;
use super::*;

pub(super) struct Editions {
    wolumonde: Option<&'static str>,
    casimir_open: bool,
    ideal_city: Option<&'static str>,
    act19side: Option<&'static str>,
    siracusano: Option<&'static str>,
    pub(super) lone_trail: Option<&'static str>,
    pub(super) volcano: Option<&'static str>,
    tuning: Option<&'static str>,
    firework_open: bool,
    gunsmith_open: bool,
    ruin_open: bool,
    snow: Option<&'static str>,
}

impl Editions {
    pub(super) fn load(pkg: &Package, now: i64) -> Self {
        Self {
            wolumonde: crate::act11d0::edition_at(pkg, now, true),
            casimir_open: activity::act13d5::edition_at(pkg, now, true).is_some(),
            ideal_city: crate::act20side::reward_id(pkg, now),
            act19side: crate::act19side::edition_at(pkg, now, true),
            siracusano: crate::act21side::edition_at(pkg, now, true),
            lone_trail: activity::act25side::edition_at(pkg, now, true),
            volcano: crate::act27side::reward_edition(pkg, now),
            tuning: crate::mission::act29side_reward_edition(pkg, now),
            firework_open: activity::act38side::edition_at(pkg, now, true).is_some(),
            gunsmith_open: activity::act42side::edition_at(pkg, now, true).is_some(),
            ruin_open: activity::act44side::active_id(pkg, now, true).is_some(),
            snow: activity::act46side::edition_at(pkg, now, true),
        }
    }

    pub(super) fn shares_stage_progress(&self, stages: &str) -> bool {
        stages.starts_with("act29side_")
            || (stages.starts_with("act19side_") && self.act19side == Some(crate::act19side::RERUN))
            || (stages.starts_with("act38side_") && self.firework_open)
            || (stages.starts_with("act46side_") && self.snow == Some(activity::act46side::RERUN))
    }
}

impl Ctx<'_> {
    pub(super) fn evaluate_definition(
        &mut self,
        pkg: &Package,
        state: &mut PlayerState,
        def: &MedalDef,
        now: i64,
        roster: Option<&RosterMedals>,
        consumption: &activity_consumption::Targets,
    ) -> Option<Derived> {
        use MedalActivity::*;
        let editions = &self.editions;
        // 未开放时跳过整枚勋章，首开没有覆盖参数时仍按表内模板回算。
        let params = match def.activity {
            Casimir if !editions.casimir_open => return None,
            LoneTrail if editions.lone_trail.is_none() => return None,
            Firework if !editions.firework_open => return None,
            Gunsmith if !editions.gunsmith_open => return None,
            Ruin if !editions.ruin_open => return None,
            Snow if editions.snow.is_none() => return None,
            Wolumonde if editions.wolumonde? == crate::act11d0::ORIGINAL => wolumonde_original_params(def),
            IdealCity if editions.ideal_city? == crate::act20side::ORIGINAL => ideal_city_original_params(pkg, def),
            Act19side => {
                let edition = editions.act19side?;
                if !crate::act19side::entered(state) {
                    return None;
                }
                if edition == crate::act19side::ORIGINAL { act19side_original_params(pkg, def) } else { None }
            }
            Siracusano if editions.siracusano? == crate::act21side::ORIGINAL => siracusano_original_params(pkg, def),
            Volcano if editions.volcano? == crate::act27side::ORIGINAL => volcano_original_params(pkg, def),
            Tuning if editions.tuning? == crate::act29side::ORIGINAL => tuning_original_params(pkg, def),
            _ => None,
        };
        let param = params.as_deref().unwrap_or(&def.params);
        let policy = if def.template == "ActivityCoinCost" { consumption.get(def) } else { None };
        if let Some(policy) = policy {
            let baseline = self.baselines.get(policy.baseline_key()).copied().unwrap_or(0);
            return policy.evaluate(pkg, state, baseline, now, |state| {
                evaluate(pkg, self, state, def, param, now)
            });
        }
        if def.activity == Dossoles {
            let edition = crate::act12side::medal_edition(pkg, now)?;
            let medal_id = def.id.as_str();
            match medal_id {
                "medal_activity_12side_03" | "medal_activity_12side_04"
                | "medal_activity_12side_11" | "medal_activity_12side_12" => {
                    let (progress, target) = crate::act12side::medal_progress(
                        state, pkg, edition, medal_id, param, &self.claimed,
                    )?;
                    return Some(Derived::Progress { progress, target });
                }
                "medal_activity_12side_05" if crate::act12side::original_edition(edition) => {
                    let spent = counter_value(state, "ActivityCoinCost|shop_act12side");
                    return Some(Derived::Progress { progress: spent, target: 10_000 });
                }
                "medal_activity_12side_06" | "medal_activity_12side_07" | "medal_activity_12side_08"
                | "medal_activity_12side_09" | "medal_activity_12side_10"
                    if crate::act12side::active_id(pkg, now).is_none() => return None,
                _ => {}
            }
        }
        // 期次覆盖参数时不能复用干员快照中的原模板结果。
        if let (Some(roster), Some(slot), None) = (roster, def.roster_slot, &params) {
            *roster.values[slot].get_or_init(|| evaluate(pkg, self, state, def, param, now))
        } else {
            evaluate(pkg, self, state, def, param, now)
        }
    }
}

fn mission_group(
    pkg: &Package,
    activity: &str,
    fixed_target: Option<usize>,
) -> Option<Vec<String>> {
    let group = activity_group(pkg, activity)?;
    let target = fixed_target.unwrap_or(group.mission_ids.len());
    Some(vec![group.mission_ids.join(";"), target.to_string()])
}

fn wolumonde_original_params(def: &MedalDef) -> Option<Vec<String>> {
    match def.id.as_str() {
        "medal_activity_11d0_09" => {
            Some(edition_params::coin_cost("act11d0", "act11d0_token_currency", 4_000).into())
        }
        "medal_activity_11d0_10" | "medal_activity_11d0_11" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("5sreActivity_", "11D0Activity_");
            Some(params)
        }
        _ => None,
    }
}

fn act19side_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act19side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_19side_03" => {
            let end = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_19side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, "act19side_token_reagents", 4_000).into())
        }
        "medal_activity_19side_05" => mission_group(pkg, ORIGINAL, None),
        _ => None,
    }
}

fn ideal_city_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act20side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_20side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_20side_03" => {
            Some(edition_params::coin_cost(id, crate::act20side::coin(id)?, 4_000).into())
        }
        "medal_activity_20side_04" => mission_group(pkg, id, Some(50)),
        _ => None,
    }
}

fn siracusano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act21side::{economy::ORIGINAL_COIN, ORIGINAL};

    match def.id.as_str() {
        "medal_activity_21side_03" => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(params)
        }
        "medal_activity_21side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, ORIGINAL_COIN, 4_000).into())
        }
        "medal_activity_21side_05" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("21sreActivity_", "21sideActivity_");
            Some(params)
        }
        _ => None,
    }
}

fn volcano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act27side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_27side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_27side_04" => mission_group(pkg, id, None),
        _ => None,
    }
}

fn tuning_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act29side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_29side_02" => {
            let deadline = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), deadline])
        }
        "medal_activity_29side_03" => {
            Some(edition_params::coin_cost(ORIGINAL, "act29side_token_erin", 4_000).into())
        }
        "medal_activity_29side_05" => mission_group(pkg, ORIGINAL, None),
        "medal_activity_29side_06" => Some(vec![ORIGINAL.into(), "20".into()]),
        "medal_activity_29side_10" | "medal_activity_29side_105" => {
            Some(vec![ORIGINAL.into(), def.params.get(1)?.clone()])
        }
        _ => None,
    }
}
