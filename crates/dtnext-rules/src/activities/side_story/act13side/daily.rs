use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{content::Activity, give_rewards, long_term, stage_available, stage_cleared, EXT, TYPE};
use crate::RuleError;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Desk {
    random: i64,
    condition: SearchCondition,
    pool: Vec<DailyMission>,
    pub board: Vec<BoardMission>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SearchCondition {
    org_id: Option<String>,
    reward: Option<SearchReward>,
}

#[derive(Deserialize, Serialize)]
struct SearchReward {
    id: String,
    #[serde(rename = "type")]
    item_type: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DailyMission {
    pub mission_id: String,
    org_id: String,
    principal_id: String,
    principal_desc_idx: usize,
    reward_group_id: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct BoardMission {
    pub mission: DailyMission,
    pub progress: Progress,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Progress {
    pub target: i64,
    pub value: i64,
}

impl Desk {
    pub fn read(state: &mut PlayerState, id: &str) -> Result<Self, RuleError> {
        state
            .get(&["activity", TYPE, id, "mission"])
            .map(serde_json::from_value)
            .transpose()
            .map(|desk| desk.unwrap_or_default())
            .map_err(|error| RuleError::internal(format!("长夜临光每日事务存档无效：{error}")))
    }

    fn write(&self, state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
        state.set_value(&["activity", TYPE, id, "mission"], json!(self))?;
        Ok(())
    }

    pub fn write_board(&self, state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
        state.set_value(
            &["activity", TYPE, id, "mission", "board"],
            json!(self.board),
        )?;
        Ok(())
    }
}

/// 客户端内容包省略了阵营池。按 PRTS 的事务来源表还原默认发布方。
fn default_org(id: &str) -> &'static str {
    match id.rsplit_once('_').and_then(|(_, n)| n.parse::<u8>().ok()) {
        Some(1..=3 | 7 | 10 | 13 | 15 | 18 | 20 | 22 | 24 | 26 | 31) => "commerce",
        Some(28..=30 | 33..=35) => "armorless",
        _ => "kazimierz",
    }
}

pub(super) fn search(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    org_id: Option<String>,
    reward_id: Option<String>,
    reward_type: Option<String>,
) -> Result<(), RuleError> {
    let id = activity.id.as_str();
    let org_id = org_id.filter(|id| !id.is_empty());
    if org_id.as_ref().is_some_and(|id| {
        !activity
            .orgs
            .get(id)
            .is_some_and(|org| now >= org.open_time)
    }) {
        return Err(RuleError::bad_request("搜索的阵营尚未开放"));
    }
    let reward = match reward_id.filter(|id| !id.is_empty()) {
        Some(id) => {
            let item = activity
                .search_items
                .iter()
                .find(|item| item.id == id)
                .filter(|item| reward_type.as_ref().is_none_or(|ty| *ty == item.item_type))
                .ok_or_else(|| RuleError::bad_request("未知的每日事务报酬"))?;
            Some(SearchReward {
                id,
                item_type: item.item_type.clone(),
            })
        }
        None => None,
    };
    let mut desk = Desk::read(state, id)?;
    if desk.random <= 0 {
        return Err(RuleError::bad_request("每日事务搜索次数不足"));
    }
    let condition = SearchCondition { org_id, reward };
    let pool = build_pool(state, package, activity, now, &desk, &condition);
    if pool.is_empty() {
        return Err(RuleError::bad_request("当前没有可接取的每日事务"));
    }
    desk.pool = pool;
    desk.condition = condition;
    desk.random -= 1;
    desk.write(state, id)
}

pub(super) fn refresh_pool(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    day: i64,
) -> Result<(), RuleError> {
    let id = activity.id.as_str();
    let path = ["dnExt", EXT, id, "poolDay"];
    if state.get_i64(&path).is_some_and(|last| day <= last) {
        return Ok(());
    }
    let mut desk = Desk::read(state, id)?;
    let condition = SearchCondition::default();
    desk.pool = build_pool(state, package, activity, now, &desk, &condition);
    desk.condition = condition;
    state.set_value(
        &["activity", TYPE, id, "flag", "mission"],
        json!(!desk.pool.is_empty()),
    )?;
    desk.write(state, id)?;
    state.set_i64(&path, day)?;
    Ok(())
}

fn build_pool(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    desk: &Desk,
    condition: &SearchCondition,
) -> Vec<DailyMission> {
    // 初次通关也会刷新候选表，种子只使用 WAL 可还原的业务时间和存档值。
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    let seed = uid
        .bytes()
        .chain(activity.id.bytes())
        .chain(now.to_le_bytes())
        .chain(desk.random.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let mut rng = StdRng::seed_from_u64(seed);
    let mut pool = Vec::new();
    for (mission_id, daily) in &activity.daily {
        if !stage_cleared(state, &daily.stage_id)
            || stage_available(state, package, now, &daily.stage_id) == Some(false)
            || desk
                .board
                .iter()
                .any(|entry| entry.mission.mission_id == *mission_id)
        {
            continue;
        }
        let home_org = default_org(mission_id);
        let available = |id: &str| activity.orgs.get(id).filter(|org| now >= org.open_time);
        let mut orgs: Vec<&str> = daily.org_pool.iter().map(String::as_str).collect();
        if orgs.is_empty() {
            orgs.push(home_org);
            if home_org != "armorless" {
                orgs.push("armorless");
            }
        }
        orgs.retain(|id| available(id).is_some());
        let org_matches = condition
            .org_id
            .as_deref()
            .filter(|wanted| orgs.contains(wanted));
        let Some(org_id) = org_matches.or_else(|| orgs.choose(&mut rng).copied()) else {
            continue;
        };
        let org = &activity.orgs[org_id];
        let Some(principal) = org.principals.choose(&mut rng) else {
            continue;
        };
        let Some(&description_count) = activity
            .principal_descriptions
            .get(principal)
            .filter(|&&count| count > 0)
        else {
            continue;
        };
        let principal_desc_idx = rng.gen_range(0..description_count);

        let groups: Vec<_> = activity
            .material_groups
            .iter()
            .filter(|(id, items)| {
                (daily.reward_pool.is_empty() || daily.reward_pool.contains(id))
                    && items.iter().any(|item| {
                        item.count == daily.agenda
                            && activity
                                .search_items
                                .iter()
                                .any(|search| search.id == item.id)
                    })
            })
            .collect();
        let matching: Vec<_> = groups
            .iter()
            .copied()
            .filter(|(_, items)| {
                condition
                    .reward
                    .as_ref()
                    .is_some_and(|wanted| items.iter().any(|item| item.id == wanted.id))
            })
            .collect();
        let reward_matches = !matching.is_empty();
        let Some((group_id, _)) = matching
            .choose(&mut rng)
            .or_else(|| groups.choose(&mut rng))
        else {
            continue;
        };
        pool.push((
            (org_matches.is_some() as i8 + reward_matches as i8),
            DailyMission {
                mission_id: mission_id.clone(),
                org_id: org_id.to_owned(),
                principal_id: principal.clone(),
                principal_desc_idx,
                reward_group_id: (*group_id).clone(),
            },
        ));
    }
    pool.shuffle(&mut rng);
    pool.sort_by_key(|(weight, _)| std::cmp::Reverse(*weight));
    pool.into_iter()
        .take(activity.pool_max)
        .map(|(_, entry)| entry)
        .collect()
}

fn index(value: i64, len: usize) -> Result<usize, RuleError> {
    usize::try_from(value)
        .ok()
        .filter(|&idx| idx < len)
        .ok_or_else(|| RuleError::bad_request("每日事务下标无效"))
}

fn cost(activity: &Activity, mission: &DailyMission) -> Result<i64, RuleError> {
    activity
        .daily
        .get(&mission.mission_id)
        .map(|def| def.agenda)
        .ok_or_else(|| RuleError::internal("每日事务配置缺失"))
}

pub(super) fn accept(
    state: &mut PlayerState,
    activity: &Activity,
    pool_idx: i64,
    board_idxs: &[i64],
) -> Result<(), RuleError> {
    let id = activity.id.as_str();
    let mut desk = Desk::read(state, id)?;
    let pool_idx = index(pool_idx, desk.pool.len())?;
    let removed: BTreeSet<_> = board_idxs
        .iter()
        .map(|&i| index(i, desk.board.len()))
        .collect::<Result<_, _>>()?;
    if removed.len() != board_idxs.len() || desk.board.len() - removed.len() >= activity.board_max {
        return Err(RuleError::bad_request("每日事务栏位无效或已满"));
    }
    let cost_to_accept = cost(activity, &desk.pool[pool_idx])?;
    let refund = removed.iter().try_fold(0, |sum, &idx| {
        Ok::<_, RuleError>(sum + cost(activity, &desk.board[idx].mission)?)
    })?;
    let agenda_path = ["activity", TYPE, id, "agenda"];
    let agenda =
        (state.get_i64(&agenda_path).unwrap_or_default() + refund).min(activity.agenda_max);
    if agenda < cost_to_accept {
        return Err(RuleError::bad_request("议程提案不足"));
    }
    for &idx in removed.iter().rev() {
        desk.board.remove(idx);
    }
    desk.board.push(BoardMission {
        mission: desk.pool.remove(pool_idx),
        progress: Progress {
            target: 1,
            value: 0,
        },
    });
    state.set_i64(&agenda_path, agenda - cost_to_accept)?;
    desk.write(state, id)
}

pub(super) fn cancel(
    state: &mut PlayerState,
    activity: &Activity,
    board_idx: i64,
) -> Result<(), RuleError> {
    let id = activity.id.as_str();
    let mut desk = Desk::read(state, id)?;
    let board_idx = index(board_idx, desk.board.len())?;
    let refund = cost(activity, &desk.board[board_idx].mission)?;
    desk.board.remove(board_idx);
    let path = ["activity", TYPE, id, "agenda"];
    let agenda = state.get_i64(&path).unwrap_or_default();
    state.set_i64(&path, (agenda + refund).min(activity.agenda_max))?;
    desk.write_board(state, id)
}

pub(super) fn commit(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    board_idx: i64,
) -> Result<Value, RuleError> {
    let id = activity.id.as_str();
    let mut desk = Desk::read(state, id)?;
    let idx = index(board_idx, desk.board.len())?;
    let entry = &desk.board[idx];
    if entry.progress.target <= 0 || entry.progress.value < entry.progress.target {
        return Err(RuleError::bad_request("每日事务尚未完成"));
    }
    let daily = activity
        .daily
        .get(&entry.mission.mission_id)
        .ok_or_else(|| RuleError::internal("每日事务配置缺失"))?;
    let org_id = &entry.mission.org_id;
    let org = activity
        .orgs
        .get(org_id)
        .ok_or_else(|| RuleError::internal("每日事务阵营配置缺失"))?;
    let material = activity
        .material_groups
        .get(&entry.mission.reward_group_id)
        .ok_or_else(|| RuleError::internal("每日事务材料组缺失"))?;
    let prestige = org
        .agenda_prestige
        .get(&daily.agenda)
        .ok_or_else(|| RuleError::internal("每日事务声望奖励缺失"))?;
    let mut rewards = daily.rewards.clone();
    rewards.extend_from_slice(material);
    rewards.push(prestige.clone());
    let (items, change) = give_rewards(state, package, now, activity, org_id, &rewards)?;
    let old_random = desk.random;
    desk.random = desk.random.saturating_add(1);
    let result = json!({"items": items, "prestige": {"orgId": org_id, "change": change}, "random": [old_random, desk.random]});
    desk.board.remove(idx);
    desk.write(state, id)?;
    let path = ["dnExt", EXT, id, "agendaSpent"];
    let spent = state
        .get_i64(&path)
        .unwrap_or_default()
        .saturating_add(daily.agenda);
    state.set_i64(&path, spent)?;
    long_term::record_daily_commit(state, activity, now)?;
    Ok(result)
}
