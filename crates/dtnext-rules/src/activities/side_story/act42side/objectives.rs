use dtnext_data::Package;
use dtnext_rules_core::character::{PROFESSION_ENUM, CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::medal::stat_number;
use serde_json::Value;


pub(super) fn matches(package: &Package, task: &str, stats: &Value, own: &[String]) -> bool {
    let extra = &stats["extraBattleInfo"];
    // TaskData 记录关卡及目标文案，战报统计键由关卡装置的日志动作写入。
    match task {
        "mission_1_1" | "mission_1_2" | "mission_2_2" | "mission_3_1" => true,
        "mission_1_3" => simple_count(extra, "trap_awake_sleep_tile", Some("trap_236_hlnpcs")) >= 5,
        "mission_4_3" => simple_count(extra, "trap_awake_sleep_tile", Some("trap_237_hlnpcb")) >= 1,
        "mission_2_3" | "mission_4_1" => {
            simple_count(extra, "character_deploy_sleep_tile", None) >= 2
        }
        "mission_2_1" => deployed(package, &stats["charStats"], own, "SNIPER"),
        "mission_3_2" => deployed(package, &stats["charStats"], own, "SPECIAL"),
        "mission_3_3" => deployed(package, &stats["charStats"], own, "TANK"),
        "mission_4_2" => deployed(package, &stats["charStats"], own, "WARRIOR"),
        _ => false,
    }
}

fn deployed(package: &Package, stats: &Value, own: &[String], profession: &str) -> bool {
    stats.as_array().into_iter().flatten().any(|row| {
        let key = &row["Key"];
        let Some(id) = key["charId"].as_str() else {
            return false;
        };
        key["counterType"] == "SPAWN"
            && stat_number(row.get("Value")) > 0
            && own.iter().any(|char_id| char_id == id)
            && package
                .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
                .and_then(|char| char.i64("Profession"))
                .and_then(|category| package.enum_name(PROFESSION_ENUM, category))
                == Some(profession)
    })
}

fn simple_count(stats: &Value, label: &str, target: Option<&str>) -> i64 {
    stats
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let mut parts = key.split(',');
            let (Some("SIMPLE"), Some(id), Some(stat), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            (stat == label && target.map_or_else(|| id.starts_with("char_"), |target| id == target))
                .then_some(stat_number(Some(value)).max(0))
        })
        .fold(0, i64::saturating_add)
}
