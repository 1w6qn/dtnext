//! 内容包提供委托日程、样片旋转和首通报酬。

use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::json;

use super::{Board, Cell, Mask, PlateSlot, ACTIVITY_TYPE, ORIGINAL, RERUN};
use crate::{RewardBundle, RuleError};

const TABLE: &str = "activity_table";
const ORIGINAL_COIN: &str = "act38side_token_ticket";
const RERUN_COIN: &str = "act38side_token_ticket_rep_1";

const FIRST_01_ID: &str = "puzzle_1";
const FIRST_01_START: i64 = 1_730_433_600;

// #01 原版：用首开截图独立抄录正选格；屏幕向上为行正、向右为列正。
const FIRST_01_TARGET: &[(i32, i32)] = &[
    (-3, 0),
    (-1, -1), (-1, 0), (-1, 1), (-1, 2),
    (0, -3), (0, -1), (0, 1), (0, 2), (0, 3),
    (1, -1), (1, 0), (1, 1), (1, 2),
    (3, 0),
];

struct FirstPlate {
    id: &'static str,
    directions: usize,
    zero: &'static [(i32, i32)],
}

// CN 2.4.01 首开表与 V080 14 个角一致。每个键和角都验证，不靠数组前缀猜题。
const FIRST_01_PLATES: [FirstPlate; 4] = [
    FirstPlate {
        id: "firework_plate_12",
        directions: 4,
        zero: &[(1, -1), (1, 0), (1, 1), (-1, 0), (-2, 0), (-3, 0)],
    },
    FirstPlate {
        id: "firework_plate_13",
        directions: 4,
        zero: &[(1, -1), (0, -1), (-1, -1)],
    },
    FirstPlate {
        id: "firework_plate_14",
        directions: 4,
        zero: &[(3, 0), (2, -1), (2, 0), (2, 1), (1, 0)],
    },
    FirstPlate {
        id: "firework_plate_15",
        directions: 2,
        zero: &[(3, 0), (-3, 0)],
    },
];

pub(super) fn is_first_01(activity: &str, puzzle: &str, schedule: &Schedule) -> bool {
    activity == ORIGINAL
        && puzzle == FIRST_01_ID
        && schedule.start == FIRST_01_START
        && schedule.order == 1
}

fn first_01_mask(cells: &[(i32, i32)], turns: usize) -> Option<Mask> {
    let mut mask = Mask::default();
    for &(mut row, mut col) in cells {
        for _ in 0..turns {
            (row, col) = (-col, row);
        }
        mask.insert(Cell { row, col })?;
    }
    Some(mask)
}

pub(crate) fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    crate::activities::shared::sidestory::edition_at(package, now, rewards, [ORIGINAL, RERUN])
}

pub(crate) fn shop_currency(edition: &str) -> Option<(&'static str, &'static str)> {
    match edition {
        ORIGINAL => Some(("shop_act38side", ORIGINAL_COIN)),
        RERUN => Some(("shop_act38sre", RERUN_COIN)),
        _ => None,
    }
}

pub(super) fn is_currency(id: &str) -> bool {
    matches!(id, ORIGINAL_COIN | RERUN_COIN)
}

pub(crate) fn currency_balance(state: &mut PlayerState, edition: &str) -> i64 {
    let Some((shop, _)) = shop_currency(edition) else {
        return 0;
    };
    state
        .get_i64(&["tshop", shop, "coin"])
        .or_else(|| state.get_i64(&["activity", ACTIVITY_TYPE, edition, "coin"]))
        .unwrap_or(0)
}

fn write_currency(state: &mut PlayerState, edition: &str, count: i64) -> Result<(), RuleError> {
    let (shop, _) =
        shop_currency(edition).ok_or_else(|| RuleError::internal("狂欢夜集市期次无效"))?;
    let balance = currency_balance(state, edition)
        .checked_add(count)
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("狂欢夜集市余额无效"))?;
    let shop_path = ["tshop", shop];
    let coin_path = ["tshop", shop, "coin"];
    if state.get(&shop_path).is_none_or(|value| value.is_null()) {
        state.set_value(
            &shop_path,
            json!({"coin": balance, "info": [], "progressInfo": {}}),
        )?;
    } else if state.get_i64(&coin_path) != Some(balance) {
        state.set_i64(&coin_path, balance)?;
    }
    let activity_path = ["activity", ACTIVITY_TYPE, edition, "coin"];
    if state.contains(&activity_path[..3]) && state.get_i64(&activity_path) != Some(balance) {
        state.set_i64(&activity_path, balance)?;
    }
    Ok(())
}

pub(crate) fn sync_currency(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
    write_currency(state, edition, 0)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let edition = match reward.id.as_str() {
        ORIGINAL_COIN => ORIGINAL,
        RERUN_COIN => RERUN,
        _ => return Ok(false),
    };
    write_currency(state, edition, reward.count)?;
    Ok(true)
}

pub(super) struct Activity {
    pub id: String,
    pub end: i64,
    pub reward_count: i64,
    pub puzzles: BTreeMap<String, Schedule>,
}

pub(super) struct Schedule {
    pub start: i64,
    pub order: usize,
}

impl Activity {
    fn read(id: &str, end: i64, detail: Record<'_>) -> Option<Self> {
        let reward_count = detail.table("ConstData")?.i64("PuzzleRewardNum")?;
        if reward_count <= 0 {
            return None;
        }
        let rows = detail.list("PuzzleInfoMap")?;
        let mut puzzles = BTreeMap::new();
        for i in 0..rows.len() {
            let entry = rows.table(i)?;
            let row = entry.table("Value")?;
            let key = row.str("PuzzleId")?;
            let start = row.i64("StartTime")?;
            let order = usize::try_from(row.i64("SortId")?).ok()?;
            if entry.str("Key") != Some(key) || order == 0 || start <= 0 || start > end {
                return None;
            }
            puzzles.insert(key.to_owned(), Schedule { start, order });
        }
        (!puzzles.is_empty()).then(|| Self {
            id: id.to_owned(),
            end,
            reward_count,
            puzzles,
        })
    }
}

pub(super) fn activities(
    package: &Package,
    now: i64,
) -> impl Iterator<Item = Result<Activity, RuleError>> + '_ {
    let list = root(package)
        .and_then(|root| root.table("Activity"))
        .and_then(|table| table.list("TypeAct38SideData"));
    list.into_iter().flat_map(entries).filter_map(move |entry| {
        let id = entry.str("Key")?;
        let basic = package.record(TABLE, "BasicInfo", id)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        if !(start..=reward_end).contains(&now)
            || package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)? != ACTIVITY_TYPE
        {
            return None;
        }
        Some(
            entry
                .table("Value")
                .and_then(|detail| Activity::read(id, end, detail))
                .ok_or_else(|| RuleError::internal(format!("烟花委托日程配置无效：{id}"))),
        )
    })
}

fn root(package: &Package) -> Option<Record<'_>> {
    package.root_record(TABLE, "clz_Torappu_ActivityTable")
}

pub(super) fn firework(package: &Package) -> Option<Record<'_>> {
    root(package)?.table("FireworkData")
}

pub(super) fn entries(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |i| list.table(i))
}

struct Plate {
    id: String,
    orientations: Vec<Mask>,
}

pub(super) struct Plates {
    all: Vec<Plate>,
}

impl Plates {
    pub fn load(package: &Package) -> Result<Self, RuleError> {
        let invalid = || RuleError::internal("烟花样片配置缺失或无效");
        let rows = firework(package)
            .and_then(|firework| firework.list("PlateData"))
            .ok_or_else(invalid)?;
        let mut all = Vec::new();
        for entry in entries(rows) {
            let row = entry.table("Value").ok_or_else(invalid)?;
            if row.bool("IsCraft").unwrap_or(false) {
                continue;
            }
            let id = row.str("PlateId").ok_or_else(invalid)?;
            let contents = row.list("PlateContents").ok_or_else(invalid)?;
            let orientations: Vec<_> = entries(contents)
                .map(|entry| {
                    let cells = entry.list("PlateContent")?;
                    let mut mask = Mask::default();
                    for i in 0..cells.len() {
                        let cell = cells.table(i)?;
                        mask.insert(Cell::read(cell)?)?;
                    }
                    (mask.0 != 0).then_some(mask)
                })
                .collect::<Option<_>>()
                .ok_or_else(invalid)?;
            if entry.str("Key") != Some(id) || !matches!(orientations.len(), 2 | 4) {
                return Err(invalid());
            }
            all.push(Plate {
                id: id.to_owned(),
                orientations,
            });
        }
        if all.len() < 6 {
            return Err(invalid());
        }
        Ok(Self { all })
    }

    /// 仅重建已有同期画面和样片表共同证实的首开题。
    pub fn first_01_board(&self) -> Option<Board> {
        let mut groups = Vec::with_capacity(FIRST_01_PLATES.len());
        let mut variants = Vec::with_capacity(14);
        for spec in FIRST_01_PLATES {
            let plate = self.all.iter().find(|plate| plate.id == spec.id)?;
            if plate.orientations.len() != spec.directions {
                return None;
            }
            groups.push(plate.id.clone());
            for (idx, &mask) in plate.orientations.iter().enumerate() {
                if mask != first_01_mask(spec.zero, idx)? {
                    return None;
                }
                variants.push((
                    PlateSlot {
                        id: plate.id.clone(),
                        idx: idx as i32,
                    },
                    mask,
                ));
            }
        }
        Some(Board {
            groups,
            variants,
            target: first_01_mask(FIRST_01_TARGET, 0)?,
            slots: 6,
            hints: 3,
        })
    }

    pub fn board_for(&self, schedule: &Schedule, verified_first_01: bool) -> Result<Board, RuleError> {
        if verified_first_01 {
            return self
                .first_01_board()
                .ok_or_else(|| RuleError::internal("原版烟花委托 #01 的样片资源不匹配"));
        }
        Ok(self.board(schedule.order))
    }

    /// 内容包只有委托日程和样片，服务器以现有样片组合出可解的本地题面。
    fn board(&self, order: usize) -> Board {
        let offset = (order - 1).wrapping_mul(5) % self.all.len();
        let plates: Vec<_> = (0..6)
            .map(|i| &self.all[(offset + i) % self.all.len()])
            .collect();
        let count = match order {
            1..=2 => 2,
            3..=10 => 3,
            _ => 4,
        };
        let target =
            plates[..count]
                .iter()
                .enumerate()
                .fold(Mask::default(), |mut target, (i, plate)| {
                    target.0 |= plate.orientations[(order + i) % plate.orientations.len()].0;
                    target
                });
        Board {
            groups: plates.iter().map(|plate| plate.id.clone()).collect(),
            variants: plates
                .iter()
                .flat_map(|plate| {
                    plate.orientations.iter().enumerate().map(|(idx, &mask)| {
                        (
                            PlateSlot {
                                id: plate.id.clone(),
                                idx: idx as i32,
                            },
                            mask,
                        )
                    })
                })
                .collect(),
            target,
            slots: count + 1,
            hints: count.min(3),
        }
    }
}
