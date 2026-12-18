//! 势力干员收集与首次集齐判定。

use super::*;

const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";

// 归属口径对齐参考实现（kernel/util/team-power.ts + character/team-power.ts）：
// 干员的 mainPower / subPower（NationId/GroupId/TeamId，另兼容直接字段）命中
// handbook_team_table 的 powerId 即视为该势力成员；一个干员可同时属于多个势力
// （国家 / 组织 / 小队）。某势力成员全部拥有 ⇒ 该势力「全员收集达成」。

struct PowerIndex {
    /// powerId → 成员干员 id 列表（只保留 handbook_team_table 里登记、且有成员的势力）。
    members: HashMap<String, Vec<String>>,
}

static POWER_INDEX: Mutex<Option<(usize, Arc<PowerIndex>)>> = Mutex::new(None);

/// 从一个记录里读势力归属（字段名兼容 PowerData 与 CharacterData 直接字段）。
pub(crate) fn power_ids_of(record: &Record<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for field in ["NationId", "GroupId", "TeamId", "PowerId"] {
        if let Some(value) = record.str(field).map(str::trim).filter(|v| !v.is_empty()) {
            out.push(value.to_string());
        }
    }
    out
}

/// 懒建势力成员表（按 package 指针缓存；内容包热更后进程重启即刷新）。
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

/// 当前存档已「全员收集」的势力数（模板 GainTeamChar 的回算口径）。
pub(super) fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    index
        .members
        .values()
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

/// 因本次获得该干员而「新达成全员收集」的势力数（同一势力只计一次）。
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

/// 事件推进：获得干员时，每新达成一个势力的全员收集计 1（模板 GainTeamChar）。
///
/// 语义对齐参考实现 mission/templates/char.ts 的 GainTeamChar 分支：
/// Param[0] 恒为 "0"（占位分支），真实目标是 Param[1]（guide_43=1、guide_48=3）；
/// 官方存档里 progress.target 恒为 1，因此写回时保留该形状、只改 value。
pub fn on_gain_team_char(
    state: &mut PlayerState,
    pkg: &Package,
    char_id: &str,
) -> Result<usize, RuleError> {
    let gained = newly_completed_powers(state, pkg, char_id);
    add_progress(state, pkg, MissionTemplate::GainTeamChar, gained)
}
