use super::Source;
use anyhow::Result;
use dtnext_data::Package;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

fn state_counts(section: &Value) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(rows) = section.as_object() {
        for row in rows.values() {
            let state = row["state"]
                .as_i64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unspecified".to_owned());
            *counts.entry(state).or_default() += 1;
        }
    }
    counts
}

fn mission_detail(package: &Package, id: &str, row: &Value) -> Value {
    let def = package.record("mission_table", "Missions", id);
    let template = def.as_ref().and_then(|def| def.str("Template"));
    let params = def.as_ref().and_then(|def| def.list("Param")).map(|list| {
        (0..list.len())
            .filter_map(|i| list.str(i))
            .collect::<Vec<_>>()
    });
    json!({"id": id, "template": template, "params": params, "progress": row["progress"]})
}

#[derive(Default)]
struct MissionProgress {
    states: serde_json::Map<String, Value>,
    pending: BTreeMap<String, Vec<Value>>,
}

fn mission_progress(seed: &Value, package: &Package) -> MissionProgress {
    let mut progress = MissionProgress::default();
    let Some(groups) = seed.pointer("/mission/missions").and_then(Value::as_object) else {
        return progress;
    };
    for (kind, records) in groups {
        progress
            .states
            .insert(kind.clone(), json!(state_counts(records)));
        if matches!(
            kind.as_str(),
            "GUIDE_V3" | "MAIN" | "SUB" | "DAILY" | "WEEKLY" | "ACTIVITY"
        ) {
            let rows = records
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, row)| row["state"].as_i64() == Some(2))
                .map(|(id, row)| mission_detail(package, id, row))
                .collect();
            progress.pending.insert(kind.clone(), rows);
        }
    }
    progress
}

fn sandbox_progress(seed: &Value) -> BTreeMap<String, Value> {
    let collection_size = |value: &Value| {
        value
            .as_array()
            .map(Vec::len)
            .or_else(|| value.as_object().map(|rows| rows.len()))
    };
    let mut sandbox = BTreeMap::new();
    if let Some(kinds) = seed
        .pointer("/sandboxPerm/template")
        .and_then(Value::as_object)
    {
        for (kind, topics) in kinds {
            for (topic, data) in topics.as_object().into_iter().flatten() {
                sandbox.insert(
                    format!("{kind}/{topic}"),
                    json!({
                        "baseLevel": data["base"]["level"].as_i64(),
                        "techPoints": data["tech"]["token"].as_i64(),
                        "knownTech": collection_size(&data["tech"]["unlock"]),
                        "cookbooks": collection_size(&data["inventory"]["cookbook"]),
                    }),
                );
            }
        }
    }
    sandbox
}

fn dorm_comfort(seed: &Value) -> Option<BTreeMap<String, Value>> {
    let rooms = seed.pointer("/building/rooms/DORMITORY")?.as_object()?;
    Some(
        rooms
            .iter()
            .filter_map(|(id, room)| {
                let score = room["comfort"].as_i64()?;
                Some((
                    id.clone(),
                    json!({"score": score, "furnished": room["diySolution"].is_object()}),
                ))
            })
            .collect(),
    )
}

fn rlv2_samples(seed: &Value) -> Option<BTreeMap<String, Value>> {
    let themes = seed.pointer("/rlv2/outer")?.as_object()?;
    Some(
        themes
            .iter()
            .map(|(id, theme)| {
                let rewards = theme["bp"]["reward"].as_object().map(|records| {
                    records
                        .values()
                        .filter(|state| state.as_i64() == Some(1) || state.as_bool() == Some(true))
                        .count()
                });
                (
                    id.clone(),
                    json!({"points": theme["bp"]["point"], "tiersSettled": rewards}),
                )
            })
            .collect(),
    )
}

fn holograph_records(seed: &Value) -> BTreeMap<&str, Vec<i64>> {
    let mut holograph = BTreeMap::new();
    if let Some(seasons) = seed
        .pointer("/recalRune/seasons")
        .and_then(Value::as_object)
    {
        for (id, season) in seasons {
            let records = season["stage"]
                .as_object()
                .into_iter()
                .flat_map(|stages| stages.values())
                .filter_map(|stage| stage["record"].as_i64())
                .filter(|record| *record > 0)
                .collect::<Vec<_>>();
            holograph.insert(id.as_str(), records);
        }
    }
    holograph
}

fn template_progress(seed: &Value, package: &Package) -> Value {
    let object_size = |pointer: &str| {
        seed.pointer(pointer)
            .and_then(Value::as_object)
            .map(|rows| rows.len())
    };
    let missions = mission_progress(seed, package);
    let welcome = seed
        .pointer("/openServerV3/checkIn/history")
        .and_then(Value::as_array);
    let medals = seed.pointer("/medal/medals").and_then(Value::as_object);
    let positive_times = |key: &str| {
        medals.map(|rows| {
            rows.values()
                .filter(|row| row[key].as_i64().is_some_and(|ts| ts > 0))
                .count()
        })
    };
    json!({
        "partitions": seed.as_object().map(|root| root.keys().collect::<Vec<_>>()),
        "tutorialProgress": seed.pointer("/status/progress"),
        "ordinaryMonthlySignInSettled": seed.pointer("/checkIn/checkInHistory").and_then(Value::as_array)
            .map(|rows| rows.iter().filter(|row| row.as_i64() == Some(0)).count()),
        "ordinarySignInTotal": seed.pointer("/checkIn/showCount"),
        "roster": object_size("/troop/chars"),
        "outfits": object_size("/skin/characterSkins"),
        "furniture": object_size("/building/furniture"),
        "enemyHandbook": object_size("/dexNav/enemy/enemies"),
        "galleryPages": object_size("/gallery/leafMap"),
        "operatorArchives": seed.pointer("/troop/addon").and_then(Value::as_object).map(|addons| {
            addons.values().filter_map(|addon| addon["story"].as_object()).map(|entries| entries.len()).sum::<usize>()
        }),
        "nameCardComponents": seed.pointer("/nameCardStyle/componentOrder").is_some()
            && seed.pointer("/nameCardStyle/skin/tmpl").is_some() && seed.pointer("/nameCardStyle/misc").is_some(),
        "medalsEarned": positive_times("fts"),
        "medalsRewardsSettled": positive_times("rts"),
        "stageStates": state_counts(&seed["dungeon"]["stages"]),
        "missionsByKindAndState": missions.states,
        "openUnsettledMissions": missions.pending,
        "welcomeSignInDays": welcome.map(|days| days.len()),
        "welcomeSignInSettled": welcome.map(|days| days.iter().filter(|status| status.as_i64() == Some(0)).count()),
        "campaignRecordedStages": object_size("/campaignsV2/instances"),
        "dormComfort": dorm_comfort(seed),
        "integratedStrategiesSamples": rlv2_samples(seed),
        "holographPositiveRecords": holograph_records(seed),
        "sandboxProgress": sandbox_progress(seed),
    })
}

pub fn print_maxed_template(path: &Path) -> Result<()> {
    let (package, _) = crate::resources::open_history_source(path)?;
    package.bind_rule_inputs(vec![dtnext_shard::RuleCatalogs::load_rlv2()?])?;
    let now = dtnext_config::clock::Clock::new(None).server_time_seconds();
    let mut state =
        dtnext_rules::save_template(dtnext_rules::SaveTemplate::Maxed, Some(&package), now)?;
    let seed: Value = dtnext_json::from_slice(&state.to_bytes())?;
    let mut overview =
        Source::MaxedTemplate.project(&seed["status"], &seed["troop"], &seed["inventory"]);
    overview["journey"] = dtnext_rules::battle::journey::project(
        &seed["status"],
        Some(&seed["dungeon"]),
        Some(&seed["dnExt"]),
        None,
    );
    overview["templateProgress"] = template_progress(&seed, &package);
    overview["templateProgress"]["gameplaySource"] = json!("originalPackage");
    overview["shopStatus"] = json!(seed["shop"].as_object());
    overview["activityShopStatus"] = json!(seed["tshop"].as_object());
    overview["rogue"] = dtnext_rules::rlv2::inspection::project(&seed["rlv2"]["current"]);
    overview["building"] =
        dtnext_rules::base_inspection::project(&seed["building"], Some(&package));
    overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(
        &seed["autochessPerm"],
        None,
        0,
        &Value::Null,
        Some(false),
    );
    println!("{overview}");
    Ok(())
}
