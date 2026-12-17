//! Player-facing projections shared by live and stopped saves. Never return raw extensions.
use dtnext_data::Package;
use serde_json::{Value, json};

pub fn catalog(package: &Package) -> Value {
    let mut stages = serde_json::Map::new();
    for id in package.keys("stage_table", "Stages").into_iter().flatten().take(20_000) {
        let Some(row) = package.record("stage_table", "Stages", &id) else { continue };
        if let Some(cost) = row.i64("ApCost") {
            stages.insert(id.to_string(), Value::from(cost.max(0)));
        }
    }
    json!({"costs": stages})
}

pub fn project(status: &Value, dungeon: Option<&Value>, ext: Option<&Value>, now: Option<i64>) -> Value {
    let cleared = dungeon.and_then(|d| d["stages"].as_object()).map(|stages| {
        stages.values().filter(|row| row["completeTimes"].as_i64().unwrap_or(0) > 0).count()
    });
    json!({
        "serverTime": now, "registered": status["registerTs"].as_i64(),
        "lastRefresh": status["lastRefreshTs"].as_i64(), "cleared": cleared,
        "phase": ext.and_then(|e| e.pointer("/onboarding/phase")).and_then(Value::as_i64),
    })
}
