use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HistoricalRules {
    dorm_lock_from: Option<i64>,
    share_visit_daily_limit: Option<i64>,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

fn authored_share_visit_limit(building: &Record<'_>) -> Option<i64> {
    let phases = building.table("MeetingData")?.list("Phases")?;
    let mut limits = (0..phases.len()).map(|index| phases.table(index)?.i64("MaxVisitorNum"));
    let limit = limits.next()??;
    // PRTS《信用》r410558：参与线索交流按日限次，与主人信息板的每周上限无关。
    (limit > 0 && limits.all(|value| value == Some(limit))).then_some(limit)
}

fn rules(package: &Package) -> std::sync::Arc<HistoricalRules> {
    package.cached_projection(|| {
        if let Some(bytes) = package.rule_data("base-historical-rules") {
            return match dtnext_json::from_slice::<HistoricalRules>(bytes) {
                Ok(rules) if rules.dorm_lock_from.is_some_and(|value| value > 0)
                    && rules.share_visit_daily_limit.is_some_and(|value| value >= 0) => rules,
                _ => {
                    tracing::warn!(content_hash = %package.content_hash, "invalid base historical rules configuration");
                    HistoricalRules::default()
                }
            };
        }
        let Some(building) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
            return HistoricalRules::default();
        };
        HistoricalRules {
            dorm_lock_from: building.table("StationManageConstData")
                .and_then(|config| config.i64("DormLockUpdateTime"))
                .filter(|time| *time > 0),
            share_visit_daily_limit: authored_share_visit_limit(&building),
            ..HistoricalRules::default()
        }
    })
}

pub fn dorm_lock_active(package: &Package, now: i64) -> Option<bool> {
    rules(package).dorm_lock_from.map(|time| now >= time)
}

pub fn share_visit_daily_limit(package: &Package) -> Option<i64> {
    rules(package).share_visit_daily_limit
}
