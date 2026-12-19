//! Project permanently available entry options, never clears or attempts.

use super::*;

fn enrolled(detail: &Record<'_>, row: &Record<'_>, now: i64) -> bool {
    row.str("EnrollId").filter(|id| !id.is_empty()).is_none_or(|id| {
        scrap::row(detail, "Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

fn native_entry(
    state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>,
    args: &CreateGameArgs, now: i64,
) -> bool {
    let mode = args.mode.as_str();
    match args.theme.as_str() {
        "rogue_1" => phantom_opening::check_entry(state, pkg, detail, args, mode, now).is_ok(),
        "rogue_2" => caerula_modes::check_entry(
            state, pkg, detail, mode, args.predefined_id.as_deref(), args.mode_grade, now,
        ).is_ok() && caerula_progress::check_entry(state, detail, mode, args.mode_grade, now).is_ok(),
        "rogue_3" => sami_progress::check_entry(state, pkg, detail, args, mode, now).is_ok(),
        "rogue_4" => sarkaz_progress::check_entry(state, pkg, detail, args, mode, now).is_ok()
            && sarkaz_mechanics::narrator(pkg, detail, args.predefined_id.as_deref(), mode, now)
                .is_ok(),
        "rogue_5" => jiyuan_progress::check_entry(state, pkg, detail, args, mode, now).is_ok(),
        "rogue_6" => blackstream_opening::check_entry(state, pkg, detail, args, mode, now).is_ok(),
        _ => false,
    }
}

/// Called only while generating the full template. Each released activity
/// row must have a real matching initialization and pass the same admission
/// functions used by CreateGame. No synthetic ending, history or run is made.
pub fn seed_template_mode_access(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64,
) -> Result<(), RuleError> {
    let mut themes = state.object_keys(&["rlv2", "outer"]).unwrap_or_default();
    themes.sort_unstable();
    for theme in themes {
        if !common::topic_open(state, pkg, &theme, now) { continue; }
        let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else { continue; };
        for mode in ["EASY", "MONTH_TEAM", "CHALLENGE"] {
            let configured = detail.records("Difficulties").any(|row| {
                row.i64("ModeDifficulty") == Some(mode_id(mode))
                    && row.i64("Grade").unwrap_or_default() == 0 && enrolled(&detail, &row, now)
            });
            if !configured { continue; }
            let path = ["rlv2", "outer", theme.as_str()];
            let Some(mut projected) = state.get(&path).filter(Value::is_object) else { continue; };
            let mut accepted = Vec::new();
            for init in detail.records("Init").filter(|row| row.i64("ModeId") == Some(mode_id(mode))) {
                let predefined = init.str("PredefinedId").filter(|id| !id.is_empty());
                if (mode == "EASY") != predefined.is_none() { continue; }
                let args = CreateGameArgs {
                    theme: theme.clone(), mode: mode.into(), mode_grade: 0,
                    predefined_id: predefined.map(str::to_owned), activity_id: None,
                    blackstream_pool_revision: BlackstreamPoolRevision::Legacy,
                };
                let mut checked = state.fork();
                // A saved entry entitlement is part of the native schema.
                // Native admission may still insist on a real run/ending or
                // previous successful challenge; those gates are unchanged.
                let mut trial = projected.clone();
                trial["collect"]["mode"][mode] = json!({"state":1,"progress":[1,1]});
                trial["collect"]["modeGrade"][mode]["0"] =
                    json!({"state":if mode == "EASY" {2} else {1},"progress":null});
                checked.set_value(&path, trial)?;
                if native_entry(&mut checked, pkg, &detail, &args, now) {
                    accepted.push(predefined.unwrap_or_default());
                }
            }
            if accepted.is_empty() { continue; }
            accepted.sort_unstable();
            accepted.dedup();
            projected["collect"]["mode"][mode] = json!({"state":1,"progress":[1,1]});
            projected["collect"]["modeGrade"][mode]["0"] =
                json!({"state":if mode == "EASY" {2} else {1},"progress":null});
            if mode == "MONTH_TEAM" {
                projected["monthTeam"]["valid"] = json!(accepted);
            } else if mode == "CHALLENGE" {
                for id in accepted {
                    let row = &mut projected["challenge"]["grade"][id];
                    if row.as_i64().unwrap_or_default() < 1 { *row = json!(1); }
                }
            }
            state.set_value(&path, projected)?;
        }
    }
    Ok(())
}
