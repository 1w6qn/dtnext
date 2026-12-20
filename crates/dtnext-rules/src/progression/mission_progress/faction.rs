use super::*;

const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";

// 干员可同时属于国家、组织和小队等多个势力。

struct PowerIndex {
    members: HashMap<String, Vec<String>>,
}

static POWER_INDEX: Mutex<Option<(usize, Arc<PowerIndex>)>> = Mutex::new(None);

pub(crate) fn power_ids_of(record: &Record<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for field in ["NationId", "GroupId", "TeamId", "PowerId"] {
        if let Some(value) = record.str(field).map(str::trim).filter(|v| !v.is_empty()) {
            out.push(value.to_string());
        }
    }
    out
}

fn power_index(package: &Package) -> Arc<PowerIndex> {
    let key = package as *const Package as usize;
    if let Some((cached, index)) = POWER_INDEX.lock().unwrap().as_ref() {
        if *cached == key {
            return Arc::clone(index);
        }
    }
    let teams = package
        .keys(HANDBOOK_TEAM_TABLE, HANDBOOK_TEAMS_CONTAINER)
        .unwrap_or_default();
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for team in teams {
        members.insert(team, Vec::new());
    }
    if let Some(chars) = package.keys(CHARACTER_TABLE, CHARACTER_CONTAINER) {
        for char_id in chars {
            let Some(record) =
                package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id.as_str())
            else {
                continue;
            };
            let mut ids = power_ids_of(&record);
            if let Some(main) = record.table("MainPower") {
                ids.extend(power_ids_of(&main));
            }
            if let Some(subs) = record.list("SubPower") {
                for index in 0..subs.len() {
                    if let Some(sub) = subs.table(index) {
                        ids.extend(power_ids_of(&sub));
                    }
                }
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                if let Some(list) = members.get_mut(&id) {
                    list.push(char_id.clone());
                }
            }
        }
    }
    members.retain(|_, list| !list.is_empty());
    let index = Arc::new(PowerIndex { members });
    *POWER_INDEX.lock().unwrap() = Some((key, Arc::clone(&index)));
    index
}

fn owned_char_ids(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return out;
    };
    for key in keys {
        let char_id = state
            .get(&["troop", "chars", key.as_str()])
            .and_then(|value| {
                value
                    .get("charId")
                    .and_then(|id| id.as_str())
                    .map(str::to_string)
            });
        if let Some(char_id) = char_id.filter(|id| !id.is_empty()) {
            out.insert(char_id);
        }
    }
    out
}

pub(super) fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    index
        .members
        .values()
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

fn newly_completed_powers(state: &mut PlayerState, pkg: &Package, new_char_id: &str) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    let mut count = 0;
    for members in index.members.values() {
        if !members.iter().any(|id| id == new_char_id) {
            continue;
        }
        if members.iter().all(|id| owned.contains(id)) {
            count += 1;
        }
    }
    count
}

// GainTeamChar 的目标在 Param[1]，存档 target 仍为 1，只更新 value。
pub fn on_gain_team_char(
    state: &mut PlayerState,
    pkg: &Package,
    char_id: &str,
) -> Result<usize, RuleError> {
    let gained = newly_completed_powers(state, pkg, char_id);
    add_progress(state, pkg, MissionTemplate::GainTeamChar, gained)
}
