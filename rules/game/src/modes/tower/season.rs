use super::*;

#[derive(Debug, Clone)]
pub(super) struct SeasonInfo {
    pub(super) id: String,
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) towers: Vec<String>,
    pub(super) replicated_towers: Vec<String>,
    pub(super) cards: Vec<String>,
    pub(super) missions: Vec<(String, MissionDef)>,
}

pub(super) struct TowerSeasons(pub(super) Vec<Arc<SeasonInfo>>);

pub(super) fn season_infos(package: &Package) -> TowerSeasons {
    let keys = some_or!(package.keys(TOWER_TABLE, SEASON_INFOS), return TowerSeasons(Vec::new()));
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let record = some_or!(package.record(TOWER_TABLE, SEASON_INFOS, &key), continue);
        let missions = package.record(TOWER_TABLE, MISSION_GROUP, &key)
            .and_then(|group| group.list("MissionIds"));
        let missions = dtnext_data::record::strings(missions)
            .filter_map(|id| {
                let record = package.record(TOWER_TABLE, MISSION_DATA, id)?;
                let def = MissionDef {
                    template: record.str("Template")?.to_owned(),
                    param: str_list(&record, "Param"),
                    rewards: tower_rewards(package, record),
                };
                Some((id.to_owned(), def))
            })
            .collect();
        let Some((start, end)) = record.i64("StartTs").zip(record.i64("EndTs")) else { continue };
        out.push(Arc::new(SeasonInfo {
            id: key,
            start,
            end,
            towers: str_list(&record, "Towers"),
            replicated_towers: str_list(&record, "ReplicatedTowers"),
            cards: str_list(&record, "SeasonCards"),
            missions,
        }));
    }
    TowerSeasons(out)
}

pub(super) fn current_season(package: Option<&Package>, now: i64) -> Option<Arc<SeasonInfo>> {
    let package = package?;
    let seasons = package.cached_projection(|| season_infos(package));
    seasons.0.iter()
        .find(|season| now >= season.start && now <= season.end)
        .cloned()
}

/// 对局内的临时增调修复还依赖干员等外部分区，只复用未开局时的周期检查。
pub(crate) fn next_idle_check(state: &mut PlayerState, package: &Package, now: i64) -> Option<i64> {
    if state.get_str(&["tower", "current", "status", "state"]).as_deref() != Some(STATE_NONE) {
        return None;
    }
    let seasons = package.cached_projection(|| season_infos(package));
    let detail = detail_const(Some(package));
    let next_period = period_end(period_start(now)).saturating_add(1);
    seasons.0.iter()
        .flat_map(|season| [season.start, season.end.saturating_add(1)])
        .chain([next_period]).chain(detail.positive("SweepStartTime")).chain(detail.positive("RecordNoResetStartTime"))
        .filter(|&ts| ts > now)
        .min()
}

pub(super) const PERIOD_CYCLE_LEN: i64 = 4;

const PERIOD_REFRESH_DAY: i64 = 16;

const PERIOD_REFRESH_HOUR: i64 = 4;

const LOCAL_TZ_OFFSET: i64 = 8 * 3600;

pub(super) fn period_start(now: i64) -> i64 {
    let local = now + LOCAL_TZ_OFFSET;
    let (mut year, mut month, _) = civil_from_days(local.div_euclid(86_400));
    let mut start =
        days_from_civil(year, month, PERIOD_REFRESH_DAY) * 86_400 + PERIOD_REFRESH_HOUR * 3600;
    if start > local {
        if month == 1 {
            year -= 1;
            month = 12;
        } else {
            month -= 1;
        }
        start =
            days_from_civil(year, month, PERIOD_REFRESH_DAY) * 86_400 + PERIOD_REFRESH_HOUR * 3600;
    }
    start - LOCAL_TZ_OFFSET
}

/// 周期结束时刻（含）：下一个周期起点 - 1（官服 `termTs` 同口径）。
pub(super) fn period_end(start: i64) -> i64 {
    // 周期最长 31 天，+32 天必然落在下一周期起点之后。
    period_start(start + 32 * 86_400) - 1
}

pub(super) fn cycles_since(season_start: i64, now: i64) -> i64 {
    let mut index = 0i64;
    let mut start = period_start(now);
    while start > season_start && index < 1_000 {
        index += 1;
        start = period_start(start - 1);
    }
    index
}
