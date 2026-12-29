use super::*;

const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";

// 干员可同时属于国家、组织和小队等多个势力。

struct PowerIndex {
    members: HashMap<String, Vec<String>>,
}

pub(crate) fn power_ids_of(record: &Record<'_>) -> Vec<String> {
    ["NationId", "GroupId", "TeamId", "PowerId"].into_iter()
        .filter_map(|field| record.str(field).map(str::trim).filter(|id| !id.is_empty()))
        .map(str::to_owned)
        .collect()
}

fn power_index(package: &Package) -> Arc<PowerIndex> {
    package.cached_projection(|| {
        let mut members: HashMap<_, Vec<String>> = package
            .keys(HANDBOOK_TEAM_TABLE, HANDBOOK_TEAMS_CONTAINER)
            .unwrap_or_default().into_iter().map(|id| (id, Vec::new())).collect();
        for (char_id, record) in package.records(CHARACTER_TABLE, CHARACTER_CONTAINER) {
            if !record.is_obtainable_operator(char_id) {
                continue;
            }
            let mut ids = std::iter::once(record)
                .chain(record.table("MainPower"))
                .chain(record.records("SubPower"))
                .flat_map(|row| power_ids_of(&row))
                .collect::<Vec<_>>();
            ids.sort();
            ids.dedup();
            for id in ids {
                if let Some(list) = members.get_mut(&id) {
                    list.push(char_id.to_owned());
                }
            }
        }
        members.retain(|_, list| !list.is_empty());
        PowerIndex { members }
    })
}

pub(super) fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = power_index(pkg);
    let owned: HashSet<_> = state.object_rows(&["troop", "chars"]).into_iter().flatten()
        .filter_map(|(_, row)| Some(row.get_str("charId")?.into_owned()))
        .filter(|id| !id.is_empty())
        .collect();
    index.members.values()
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

pub fn on_gain_team_char(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
    MissionExecutor::new(state, pkg).apply(MissionTemplate::GainTeamChar, |state, meta| {
        Some(ProgressUpdate::Maximum(evaluate_value(state, pkg, meta)))
    })
}
