use dtnext_rules_core::some_or;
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
        for char_id in package.keys(CHARACTER_TABLE, CHARACTER_CONTAINER).unwrap_or_default() {
            let record = some_or!(package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, &char_id), continue);
            let mut ids = std::iter::once(record)
                .chain(record.table("MainPower"))
                .chain(record.records("SubPower"))
                .flat_map(|row| power_ids_of(&row))
                .collect::<Vec<_>>();
            ids.sort();
            ids.dedup();
            for id in ids {
                if let Some(list) = members.get_mut(&id) {
                    list.push(char_id.clone());
                }
            }
        }
        members.retain(|_, list| !list.is_empty());
        PowerIndex { members }
    })
}

fn count_powers(state: &mut PlayerState, pkg: &Package, gained: Option<&str>) -> i64 {
    let index = power_index(pkg);
    let owned: HashSet<_> = state.object_rows(&["troop", "chars"]).into_iter().flatten()
        .filter_map(|(_, row)| Some(row.get_str("charId")?.into_owned()))
        .filter(|id| !id.is_empty())
        .collect();
    index.members.values()
        .filter(|members| gained.is_none_or(|id| members.iter().any(|member| member == id)))
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

pub(super) fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    count_powers(state, pkg, None)
}

// GainTeamChar 的目标在 Param[1]，存档 target 仍为 1，只更新 value。
pub fn on_gain_team_char(state: &mut PlayerState, pkg: &Package, char_id: &str) -> RuleResult<usize> {
    let gained = count_powers(state, pkg, Some(char_id));
    add_progress(state, pkg, MissionTemplate::GainTeamChar, gained)
}
