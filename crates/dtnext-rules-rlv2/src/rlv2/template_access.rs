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
        let any_normal = detail.records("Difficulties").any(|row| {
            row.i64("ModeDifficulty") == Some(mode_id("NORMAL")) && enrolled(&detail, &row, now)
        });
        if any_normal {
            development::seed_template_growth(state, pkg, &theme, now)?;
        }
        for mode in ["EASY", "NORMAL", "HARD", "MONTH_TEAM", "CHALLENGE"] {
            let mut grades: Vec<_> = detail.records("Difficulties").filter(|row| {
                row.i64("ModeDifficulty") == Some(mode_id(mode)) && enrolled(&detail, row, now)
            }).map(|row| row.i64("Grade").unwrap_or(0)).filter(|grade| *grade >= 0).collect();
            grades.sort_unstable();
            grades.dedup();
            for grade in grades {
                seed_mode_grade(state, pkg, &detail, &theme, mode, grade, now)?;
            }
        }
    }
    Ok(())
}

fn seed_mode_grade(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    theme: &str,
    mode: &str,
    grade: i64,
    now: i64,
) -> Result<(), RuleError> {
    let path = ["rlv2", "outer", theme];
    let Some(mut projected) = state.get(&path).filter(Value::is_object) else { return Ok(()); };
    let mut accepted = Vec::new();
    let mut bands = std::collections::BTreeSet::new();
    for init in detail.records("Init").filter(|row| row.i64("ModeId") == Some(mode_id(mode))) {
        let predefined = init.str("PredefinedId").filter(|id| !id.is_empty());
        if matches!(mode, "EASY" | "NORMAL" | "HARD") != predefined.is_none() { continue; }
        let Some(confirmed_init) = opening::find_init_row(detail, mode, grade, predefined) else { continue; };
        let args = CreateGameArgs {
            theme: theme.into(), mode: mode.into(), mode_grade: grade,
            predefined_id: predefined.map(str::to_owned), activity_id: None,
            blackstream_pool_revision: BlackstreamPoolRevision::Legacy,
        };
        let mut checked = state.fork();
        // A saved entry entitlement is part of the native schema.
        // Native admission may still insist on a real run/ending or
        // previous successful challenge; those gates are unchanged.
        let mut trial = projected.clone();
        grant_entry(&mut trial, theme, mode, grade);
        checked.set_value(&path, trial)?;
        if native_entry(&mut checked, pkg, detail, &args, now) {
            accepted.push(predefined.unwrap_or_default());
            if mode == "NORMAL" {
                bands.extend(vec_strings(&confirmed_init, "InitialBandRelic"));
            }
        }
    }
    if accepted.is_empty() { return Ok(()); }
    accepted.sort_unstable();
    accepted.dedup();
    grant_entry(&mut projected, theme, mode, grade);
    // Only rows in an admitted, released INIT are eligible. Development and
    // account-mastery substitutions remain owned by their native handlers.
    // Levelled variants use the same saved ownership flag as base squads;
    // the ordinary opening list still applies each difficulty's authored
    // whitelist and keeps only the highest tier within a family.
    let refs = band_ref_rows(detail);
    for id in bands {
        let variant = refs.iter().find(|(key, row)| key == &id && row.band_level > 0);
        let special_mastery = matches!(id.as_str(), "rogue_5_band_4" | "rogue_6_band_22");
        let native_growth = theme == "rogue_6" && (variant.is_some() || development::band_gate(&id).is_some());
        if !special_mastery && !native_growth && projected["collect"]["band"][&id]["state"].as_i64().unwrap_or(0) == 0 {
            projected["collect"]["band"][&id] = json!({"state":1,"progress":null});
        }
    }
    if mode == "MONTH_TEAM" {
        projected["monthTeam"]["valid"] = json!(accepted);
    } else if mode == "CHALLENGE" {
        for id in accepted {
            let row = &mut projected["challenge"]["grade"][id];
            if row.as_i64().unwrap_or_default() < 1 { *row = json!(1); }
        }
    }
    state.set_value(&path, projected)?;
    Ok(())
}

fn grant_entry(outer: &mut Value, theme: &str, mode: &str, grade: i64) {
    let mode_entry = &mut outer["collect"]["mode"][mode];
    if mode_entry["state"].as_i64().unwrap_or(0) < 1 {
        *mode_entry = if mode == "NORMAL" {
            json!({"state":1,"progress":null})
        } else {
            json!({"state":1,"progress":[1,1]})
        };
    }
    let level = &mut outer["collect"]["modeGrade"][mode][grade.to_string()];
    // Caerula's normal admission requires the native value 2 for nonzero
    // difficulties. Elsewhere state >= 1 means available, not completed.
    let unlocked = if mode == "EASY" || (theme == "rogue_2" && mode == "NORMAL") || theme == "rogue_3" { 2 } else { 1 };
    if level["state"].as_i64().unwrap_or(0) < unlocked {
        *level = json!({"state":unlocked,"progress":null});
    }
}
