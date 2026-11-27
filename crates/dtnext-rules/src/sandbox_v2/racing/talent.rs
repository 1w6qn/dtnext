use serde_json::{Value, json};

use super::Context;

// PC 2.7.91, resVersion 26-11-13-06-34-18-84612175. The ability bundle
// supplies the prefab keys and buff_template_holder supplies the action
// graphs. The public track data describes the bonuses. Timings, healing
// strength and force not published by either source use local values.
const SPEED: &str = "addition@racing_max_move_speed";
const ACCELERATION: &str = "addition@racing_acceleration";
const STAMINA: &str = "addition@racing_max_hp";
const ENDURANCE: &str = "addition@racing_endurance";

pub(super) fn learned(ctx: &Context<'_>, id: &str) -> Value {
    if ctx.data["racingData"]["racerTalentInfo"][id]["talentType"].as_i64() != Some(1) {
        return Value::Null;
    }

    let (prefab, fields): (u8, &[(&str, f64)]) = match id {
        "talent_racing_1" => (
            1,
            &[("duration", 60.0), ("duration_2", 20.0), (SPEED, 15.0)],
        ),
        "talent_racing_2" => (2, &[(SPEED, 5.0)]),
        "talent_racing_3" => (3, &[("duration", 5.0), (ACCELERATION, 15.0)]),
        "talent_racing_4" => (4, &[("duration", 3.0), (SPEED, 15.0)]),
        "talent_racing_5" => (3, &[("duration", 3.0), (SPEED, 10.0)]),
        "talent_racing_6" => (2, &[(SPEED, 3.0), (ACCELERATION, 5.0)]),
        "talent_racing_7" => (7, &[("duration", 10.0)]),
        "talent_racing_8" => (8, &[("first_trigger_interval", 40.0), (SPEED, 7.0)]),
        "talent_racing_9" => (2, &[(ACCELERATION, 7.0)]),
        "talent_racing_10" => (13, &[("move_speed", 40.0), (ACCELERATION, 10.0)]),
        "talent_racing_11" => (11, &[("current_hp_ratio", 0.5), ("hp_ratio", 0.25)]),
        "talent_racing_12" => (12, &[("multiplier@racing_max_hp", 1.0)]),
        "talent_racing_13" => (13, &[("move_speed", 40.0), (ENDURANCE, 7.0)]),
        "talent_racing_14" => (14, &[("range_radius", 2.0), (ENDURANCE, 12.0)]),
        "talent_racing_15" => (15, &[(ENDURANCE, 10.0)]),
        "talent_racing_16" => (2, &[(STAMINA, 10.0)]),
        "talent_racing_17" => (2, &[(ENDURANCE, 7.0)]),
        "talent_racing_18" => (2, &[(STAMINA, 7.0), (ENDURANCE, 5.0)]),
        "talent_racing_19" => (19, &[("racing_force_level_add", 2.0)]),
        "talent_racing_20" => (20, &[("racing_force_level_add", -1.0)]),
        "talent_racing_21" => (21, &[("range_radius", 2.0), ("force", 2.0)]),
        "talent_racing_22" => (22, &[("range_radius", 2.0), ("force", 3.0)]),
        "talent_racing_23" => (23, &[("racing_speed_loss_scaler", 0.0)]),
        _ => return Value::Null,
    };

    let mut blackboard =
        vec![json!({"key": "key", "value": 0, "valueStr": format!("sandbox_1_racing_t_{prefab}")})];
    blackboard.extend(
        fields
            .iter()
            .map(|(key, value)| json!({"key": key, "value": value, "valueStr": null})),
    );
    if prefab == 7 {
        blackboard.extend(
            ctx.data["racingData"]["racingItemInfo"]["item_racing_1"]["blackboard"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| {
                    entry["key"]
                        .as_str()
                        .is_some_and(|key| key.starts_with("multiplier@"))
                })
                .cloned(),
        );
    }
    Value::Array(blackboard)
}
