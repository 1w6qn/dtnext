use super::*;
use dtnext_rules_core::tables::{MEDAL_CONTAINER, MEDAL_TABLE};

const MISSIONS: &[&str] = &["mission", "missions", "ACTIVITY"];

pub(super) fn refresh(state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
    if let Some(package) = package {
        update_missions(state, package, now)?;
        update_medals(state, package, now)?;
    }
    Ok(())
}

fn update_missions(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let list = some_or!(
        package
            .root(TABLE)
            .and_then(|root| root.list("MissionData")),
        return Ok(())
    );
    let mut aggregate = Vec::new();
    for mission in list.records() {
        if mission.str("MissionGroup") != Some(ACTIVITY_ID) {
            continue;
        }
        let id = some_or!(mission.str("Id"), continue);
        let params = some_or!(mission.list("Param"), continue);
        let template = mission.str("Template").unwrap_or_default();
        if template == "ArkhubMissionCompleted" {
            if let Some(required) = params.str(2) {
                aggregate.push((id, required));
            }
            continue;
        }
        let parameter = if template == "ArkhubDailyMissionCompleted" {
            4
        } else {
            2
        };
        let target = some_or!(
            params
                .str(parameter)
                .and_then(|n| n.parse::<i64>().ok())
                .filter(|n| *n > 0),
            continue
        );
        let Some((counter, in_window)) = mission_counter(template, params, now) else {
            continue;
        };
        let value = if in_window {
            state.get_i64_or_zero(&private(counter))
        } else {
            0
        };
        update_mission(state, id, value, target)?;
    }
    for (id, required) in aggregate {
        let value = state.get_i64_or_zero(&["dnExt", "arkhub", "guideFlags", required]);
        update_mission(state, id, i64::from(value > 0), 1)?;
    }
    Ok(())
}

fn mission_counter(
    template: &str,
    params: dtnext_data::List<'_>,
    now: i64,
) -> Option<(&'static str, bool)> {
    let counter = match template {
        "ArkhubCreatureCollection" if params.str(3) == Some("arkhubMissionCollection2") => {
            return Some(("activeCreatureCollected", now >= PHASE_TWO));
        }
        "ArkhubCreatureCollection" => "creatureCollected",
        "ArkhubCreatureCaptured" if params.str(3) == Some("2") => "pheromoneScans",
        "ArkhubCreatureExchange" => "creatureExchanged",
        "ArkhubPassDexBattle" => "duelCount",
        "ArkhubPublishPixelArt" => "pixelPublished",
        "ArkhubCollectPixelArt" => "pixelCollected",
        "ArkhubDailyMissionCompleted" => {
            let start = params.str(2).and_then(local_timestamp);
            let end = params.str(3).and_then(local_timestamp);
            let counter = if start.is_some_and(|ts| ts >= PHASE_TWO) {
                "phaseTwoSupplyDays"
            } else {
                "dailySupplyDays"
            };
            let active = start
                .zip(end)
                .is_some_and(|(start, end)| (start..=end).contains(&now));
            return Some((counter, active));
        }
        _ => return None,
    };
    Some((counter, true))
}

fn local_timestamp(value: &str) -> Option<i64> {
    let mut parts = value.split(['-', '/', ' ', ':']).map(str::parse::<i64>);
    let [year, month, day, hour, minute, second] =
        [(); 6].map(|_| parts.next().and_then(Result::ok));
    let days = dtnext_rules_core::calendar::days_from_civil(year?, month?, day?);
    Some(days * 86_400 + (hour? - 8) * 3600 + minute? * 60 + second?)
}

fn update_medals(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let counters = [
        ("medal_activity_1arkhub_01", "pixelCollected", None),
        ("medal_activity_1arkhub_02", "creatureCollected", None),
        (
            "medal_activity_1arkhub_025",
            "creatureCollected",
            Some("alterCollected"),
        ),
    ];
    for (id, counter, extra) in counters {
        let Some(params) = package
            .record(MEDAL_TABLE, MEDAL_CONTAINER, id)
            .and_then(|row| row.list("UnlockParam"))
        else {
            continue;
        };
        let Some(target) = params
            .str(2)
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|&target| target > 0)
        else {
            continue;
        };
        let path = ["medal", "medals", id];
        let mut entry = state
            .get(&path)
            .unwrap_or_else(|| json!({"id": id, "fts": -1, "rts": -1}));
        if entry["fts"].as_i64().is_some_and(|ts| ts > 0) {
            continue;
        }
        let eligible = extra.is_none_or(|counter| {
            let required = params
                .str(3)
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(1);
            state.get_i64_or_zero(&private(counter)) >= required
        });
        let prior = entry["val"][0][0].i64_or_zero();
        let mut current = if eligible {
            state.get_i64_or_zero(&private(counter))
        } else {
            0
        };
        if counter == "pixelCollected" {
            let npc_pixels = state
                .object_len(&private("npcPixelArts"))
                .unwrap_or_default();
            current = current.saturating_add(npc_pixels as i64);
        }
        let value = prior.max(current).min(target);
        entry["val"] = json!([[value, target]]);
        if value >= target {
            entry["fts"] = json!(now);
        }
        write(state, &path, entry)?;
    }
    Ok(())
}

fn update_mission(state: &mut PlayerState, id: &str, value: i64, target: i64) -> RuleResult {
    let path = [MISSIONS[0], MISSIONS[1], MISSIONS[2], id];
    let mut mission = state.get(&path).unwrap_or_else(|| json!({}));
    let status = mission["state"].i64_or_zero();
    if status == dtnext_rules_core::mission::MISSION_STATE_CLAIMED {
        return Ok(());
    }
    let prior = mission["progress"][0]["value"].i64_or_zero();
    let value = value.max(prior).clamp(0, target);
    mission["state"] = json!(dtnext_rules_core::mission::MISSION_STATE_ACTIVE);
    mission["progress"] = json!([{"value": value, "target": target}]);
    write(state, &path, mission)
}
