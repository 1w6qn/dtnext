use super::*;

impl<'a> Editions<'a> {
    pub(crate) fn load(pkg: &'a Package, now: i64) -> Self {
        Self { pkg, now }
    }

    pub(crate) fn shares_stage_progress(&self, stages: &str) -> bool {
        stages.starts_with("act29side_")
            || (stages.starts_with("act19side_") && crate::act19side::edition_at(self.pkg, self.now, true) == Some(crate::act19side::RERUN))
            || stages.starts_with("act38side_")
            || (stages.starts_with("act46side_") && activity::act46side::edition_at(self.pkg, self.now, true) == Some(activity::act46side::RERUN))
    }

    pub(crate) fn select(
        &self,
        state: &mut PlayerState,
        def: &MedalDef,
        baselines: &HashMap<&str, i64>,
        consumption: &activity_consumption::Targets,
    ) -> Option<Selection> {
        let (pkg, now) = (self.pkg, self.now);
        if def.template == "ActivityCoinCost" {
            return consumption.get(def)?.evaluate(pkg, state, baselines, now).map(Selection::Computed);
        }
        if def.id.starts_with("medal_activity_19side_") && !crate::act19side::entered(state) {
            return None;
        }
        if def.id.starts_with("medal_activity_12side_") {
            return dossoles_selection(state, pkg, now, def);
        }
        Some(Selection::Table)
    }
}

fn dossoles_selection(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    def: &MedalDef,
) -> Option<Selection> {
    let edition = crate::act12side::medal_edition(pkg, now)?;
    let medal_id = def.id.as_str();
    match medal_id {
        "medal_activity_12side_04"
        | "medal_activity_12side_11" | "medal_activity_12side_12" => {
            let (progress, target) = crate::act12side::medal_progress(
                state, pkg, edition, medal_id, &def.params,
            )?;
            Some(Selection::Computed(Derived::Progress { progress, target }))
        }
        "medal_activity_12side_06" | "medal_activity_12side_07" | "medal_activity_12side_08"
        | "medal_activity_12side_09" | "medal_activity_12side_10"
            if crate::act12side::active_id(pkg, now).is_none() => None,
        _ => Some(Selection::Table),
    }
}
