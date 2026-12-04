use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::{
    TABLE, activity_seed, bad_request, game_day_key, grant_activity_rewards, orundum_receipt,
    request_string, require_dyn_act_config, require_type, response_field,
};
use crate::{GrantedItem, RuleError, grant::RewardBundle, random::next_u64};

const GRID_WIDTH: u8 = 10;
const BOARD_SIZE: u64 = (GRID_WIDTH as u64) * (GRID_WIDTH as u64);
const SEGMENT_ENDS: [i64; 3] = [5, 10, 14];
const BOARD_SEED_SALT: u64 = 0x671d_6ac4;
const VEIN: u8 = 2;

#[derive(Clone, Copy)]
pub(super) enum Version {
    Original,
    V2,
}

impl Version {
    fn state_key(self) -> &'static str {
        match self {
            Self::Original => "GRID_GACHA",
            Self::V2 => "GRID_GACHA_V2",
        }
    }
}

struct ActivityDay {
    first: i64,
    index: i64,
    last: i64,
}

impl ActivityDay {
    fn read(package: &Package, id: &str, now: i64) -> Result<Self, RuleError> {
        let basic = package
            .record(TABLE, "BasicInfo", id)
            .ok_or_else(|| bad_request(format!("未知活动：{id}")))?;
        let start = basic
            .i64("StartTime")
            .filter(|start| *start > 0)
            .ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少有效开始时间")))?;
        let end = basic
            .i64("EndTime")
            .filter(|end| *end >= start)
            .ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少有效结束时间")))?;
        if !(start..=end).contains(&now) {
            return Err(bad_request("当前不在矿区开放时间内"));
        }
        let first = game_day_key(start);
        Ok(Self {
            first,
            index: game_day_key(now) - first + 1,
            last: game_day_key(end) - first + 1,
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Position {
    x: u8,
    y: u8,
}

impl Position {
    fn from_cell(cell: u64) -> Self {
        let cell = cell as u8;
        Self {
            x: cell / GRID_WIDTH,
            y: cell % GRID_WIDTH,
        }
    }

    fn pair(self) -> [u8; 2] {
        [self.x, self.y]
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct OriginalState {
    last_day: bool,
    first_day: bool,
    opened_position: Vec<u8>,
    opened_type: u8,
    reward_count: i64,
    grand_positions: Vec<[u8; 2]>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OriginalProgress {
    day: i64,
    found_vein: bool,
    added_position: Option<[u8; 2]>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Today {
    index: i64,
    done: u8,
    pos: Position,
    #[serde(rename = "type")]
    ore_type: u8,
    count: i64,
    is_gift: u8,
    new_position: Vec<Position>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct V2State {
    today: Today,
    matrix: Vec<Position>,
    best_ratio: f64,
    best_segments: [i8; 3],
}

#[derive(Clone, Copy)]
struct Payouts {
    normal: i64,
    critical_min: i64,
    critical_max: i64,
    grand: i64,
    critical_percent: u64,
}

impl Payouts {
    fn read(package: &Package, id: &str, version: Version) -> Result<Self, RuleError> {
        if matches!(version, Version::Original) {
            // 兔子谷的内容表仅下发规则文本，300 与 1800 为公开档位。
            return Ok(Self {
                normal: 300,
                critical_min: 400,
                critical_max: 800,
                grand: 1800,
                critical_percent: 25,
            });
        }
        let config = require_dyn_act_config(package, id)?;
        let parse = |s: &str| s.trim().parse::<i32>().ok().map(i64::from);
        let (normal, grand, critical_min, critical_max) = (|| {
            let normal = parse(config["normalCount"].as_str()?)?;
            let grand = parse(config["grandCount"].as_str()?)?;
            let (min, max) = config["criticalCount"].as_str()?.split_once('~')?;
            Some((normal, grand, parse(min)?, parse(max)?))
        })()
        .filter(|&(normal, grand, min, max)| {
            0 < normal && normal < min && min <= max && max < grand
        })
        .ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少有效矿石奖励配置")))?;
        Ok(Self {
            normal,
            critical_min,
            critical_max,
            grand,
            critical_percent: 50,
        })
    }

    fn draw(self, vein: bool, seed: &mut u64) -> (u8, i64) {
        if vein {
            (VEIN, self.grand)
        } else if next_u64(seed) % 100 < self.critical_percent {
            let steps = (self.critical_max - self.critical_min) / 100 + 1;
            (
                1,
                self.critical_min + 100 * (next_u64(seed) % steps as u64) as i64,
            )
        } else {
            (0, self.normal)
        }
    }
}

fn stored<T: DeserializeOwned>(
    state: &mut PlayerState,
    path: &[&str],
) -> Result<Option<T>, RuleError> {
    state
        .get(path)
        .map(|value| {
            serde_json::from_value(value).map_err(|error| {
                RuleError::internal(format!("矿区存档 {} 无效：{error}", path.join(".")))
            })
        })
        .transpose()
}

fn write_progress(
    state: &mut PlayerState,
    version: Version,
    id: &str,
    progress: impl Serialize,
) -> Result<(), RuleError> {
    let activity =
        serde_json::to_value(progress).map_err(|error| RuleError::internal(error.to_string()))?;
    state.set_value(&["activity", version.state_key(), id], activity)?;
    Ok(())
}

fn add_veins(
    matrix: &mut Vec<Position>,
    count: usize,
    opened: Option<Position>,
    seed: &mut u64,
) -> Vec<Position> {
    let mut candidates: Vec<_> = (0..BOARD_SIZE)
        .map(Position::from_cell)
        .filter(|position| Some(*position) != opened && !matrix.contains(position))
        .collect();
    let new_positions: Vec<_> = (0..count.min(candidates.len()))
        .map(|_| {
            let index = (next_u64(seed) % candidates.len() as u64) as usize;
            candidates.swap_remove(index)
        })
        .collect();
    matrix.extend(&new_positions);
    new_positions
}

fn open_cell(matrix: &[Position], guaranteed: bool, seed: &mut u64) -> Position {
    let roll = next_u64(seed);
    if guaranteed {
        matrix[(roll % matrix.len() as u64) as usize]
    } else {
        Position::from_cell(roll % BOARD_SIZE)
    }
}

fn original_state(
    state: &mut PlayerState,
    id: &str,
    day: &ActivityDay,
) -> Result<(OriginalState, OriginalProgress), RuleError> {
    let mut activity: OriginalState =
        stored(state, &["activity", Version::Original.state_key(), id])?.unwrap_or_default();
    let mut progress: OriginalProgress = stored(state, &["dnExt", "gridGacha", id])?
        .unwrap_or_else(|| {
            // 导入的初版客户端存档只有当日落点，跨日锚来自玩家同步时间。
            let done = !activity.opened_position.is_empty();
            let first = day.first;
            let saved_day = state
                .get_i64(&["status", "lastRefreshTs"])
                .filter(|_| done)
                .map_or(day.index, |ts| {
                    (game_day_key(ts) - first + 1).clamp(0, day.last)
                });
            OriginalProgress {
                day: saved_day,
                found_vein: done && activity.opened_type == VEIN,
                added_position: None,
            }
        });
    if progress.day > day.index {
        return Err(bad_request("当前活动日早于已保存的矿区进度"));
    }
    if progress.day != day.index {
        progress.day = day.index;
        progress.added_position = None;
        activity.opened_position.clear();
        activity.opened_type = 0;
        activity.reward_count = 0;
    }
    activity.first_day = day.index == 1;
    activity.last_day = day.index == day.last;
    if activity.grand_positions.is_empty() {
        let mut seed = activity_seed(state, id, BOARD_SEED_SALT);
        let mut matrix = Vec::new();
        add_veins(&mut matrix, 2, None, &mut seed);
        activity.grand_positions = matrix.into_iter().map(Position::pair).collect();
    }
    Ok((activity, progress))
}

fn save_original(
    state: &mut PlayerState,
    id: &str,
    activity: OriginalState,
    progress: OriginalProgress,
) -> Result<(), RuleError> {
    let private =
        serde_json::to_value(progress).map_err(|error| RuleError::internal(error.to_string()))?;
    state.set_value(&["dnExt", "gridGacha", id], private)?;
    write_progress(state, Version::Original, id, activity)
}

fn v2_state(state: &mut PlayerState, id: &str, day: &ActivityDay) -> Result<V2State, RuleError> {
    let mut activity: V2State =
        stored(state, &["activity", Version::V2.state_key(), id])?.unwrap_or_default();
    if activity.today.index > day.index {
        return Err(bad_request("当前活动日早于已保存的矿区进度"));
    }
    if activity.today.index != day.index {
        activity.today = Today {
            index: day.index,
            ..Today::default()
        };
    }
    for (status, end) in activity.best_segments.iter_mut().zip(SEGMENT_ENDS) {
        if *status == 0 && day.index > end {
            *status = 2;
        }
    }
    if activity.matrix.is_empty() {
        let mut seed = activity_seed(state, id, BOARD_SEED_SALT);
        add_veins(&mut activity.matrix, 3, None, &mut seed);
    }
    activity.best_ratio = activity.matrix.len() as f64 / BOARD_SIZE as f64;
    Ok(activity)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    version: Version,
) -> Result<(), RuleError> {
    let day = ActivityDay::read(package, id, now)?;
    match version {
        Version::Original => {
            let (activity, progress) = original_state(state, id, &day)?;
            save_original(state, id, activity, progress)
        }
        Version::V2 => {
            let activity = v2_state(state, id, &day)?;
            write_progress(state, version, id, activity)
        }
    }
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    body: &Value,
    version: Version,
    mut seed: u64,
) -> Result<Map<String, Value>, RuleError> {
    let id = request_string(body, "activityId")?;
    require_type(package, id, version.state_key())?;
    let day = ActivityDay::read(package, id, now)?;
    let grant = |state, count| {
        grant_activity_rewards(
            state,
            package,
            now,
            id,
            &[RewardBundle::new("4003", count, "DIAMOND_SHD")],
            None,
        )
    };
    let payouts = Payouts::read(package, id, version)?;
    match version {
        Version::Original => {
            let (mut activity, mut progress) = original_state(state, id, &day)?;
            if !activity.opened_position.is_empty() {
                let items = [orundum_receipt(activity.reward_count)];
                return Ok(original_response(&activity, &progress, &items));
            }
            let mut matrix: Vec<_> = activity
                .grand_positions
                .iter()
                .map(|&[x, y]| Position { x, y })
                .collect();
            let position = open_cell(
                &matrix,
                activity.last_day && !progress.found_vein,
                &mut seed,
            );
            let vein = matrix.contains(&position);
            (activity.opened_type, activity.reward_count) = payouts.draw(vein, &mut seed);
            activity.opened_position = position.pair().to_vec();
            progress.found_vein |= vein;
            if !vein {
                progress.added_position = add_veins(&mut matrix, 1, Some(position), &mut seed)
                    .first()
                    .map(|position| position.pair());
                activity.grand_positions = matrix.into_iter().map(Position::pair).collect();
            }
            let items = grant(state, activity.reward_count)?;
            let response = original_response(&activity, &progress, &items);
            save_original(state, id, activity, progress)?;
            Ok(response)
        }
        Version::V2 => {
            let mut activity = v2_state(state, id, &day)?;
            if activity.today.done == 1 {
                return Ok(response_field("items", &[orundum_receipt(activity.today.count)]));
            }
            let segment = SEGMENT_ENDS.iter().position(|end| day.index <= *end);
            let guaranteed = segment
                .is_some_and(|i| day.index == SEGMENT_ENDS[i] && activity.best_segments[i] == 0);
            let position = open_cell(&activity.matrix, guaranteed, &mut seed);
            let vein_index = activity.matrix.iter().position(|&cell| cell == position);
            let mut added = Vec::new();
            if let Some(index) = vein_index {
                if activity.matrix.len() > 1 {
                    activity.matrix.remove(index);
                }
                if let Some(segment) = segment {
                    activity.best_segments[segment] = 1;
                }
            } else {
                added = add_veins(&mut activity.matrix, 2, Some(position), &mut seed);
            }
            let (ore_type, count) = payouts.draw(vein_index.is_some(), &mut seed);
            activity.today = Today {
                index: day.index,
                done: 1,
                pos: position,
                ore_type,
                count,
                is_gift: u8::from(guaranteed),
                new_position: added,
            };
            activity.best_ratio = activity.matrix.len() as f64 / BOARD_SIZE as f64;
            let items = grant(state, count)?;
            write_progress(state, version, id, activity)?;
            Ok(response_field("items", &items))
        }
    }
}

fn original_response(
    activity: &OriginalState,
    progress: &OriginalProgress,
    items: &[GrantedItem],
) -> Map<String, Value> {
    let mut response = response_field("rewards", items);
    let added = progress
        .added_position
        .map_or_else(Vec::new, |position| position.to_vec());
    response.insert(
        "openedPosition".into(),
        serde_json::json!(activity.opened_position),
    );
    response.insert("openedType".into(), Value::from(activity.opened_type));
    response.insert("addGrandPosition".into(), serde_json::json!(added));
    response
}
