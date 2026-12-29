use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use crate::activities::shared::window::ActivityWindow;
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use crate::activities::shared::currency::ShopCoin;
use super::{Board, Cell, Mask, PlateSlot, ACTIVITY_TYPE, ORIGINAL, RERUN};

const ORIGINAL_COIN: &str = "act38side_token_ticket";
const RERUN_COIN: &str = "act38side_token_ticket_rep_1";

pub(crate) use dtnext_rules_core::activity::act38side::edition_at;

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, "shop_act38side", ORIGINAL_COIN), (RERUN, "shop_act38sre", RERUN_COIN)]
    => |state, edition, shop, _item, gain| {
        let wallet = ShopCoin::new(shop, ["activity", ACTIVITY_TYPE, edition, "coin"]);
        let balance = wallet.balance(state).checked_add(gain).filter(|&n| n >= 0).or_internal("狂欢夜集市余额无效")?;
        wallet.sync_existing_activity(state, balance, true)
    }
}

pub(crate) fn shop_currency(edition: &str) -> Option<(&'static str, &'static str)> {
    let (_, shop, item) = CURRENCIES.into_iter().find(|&(id, _, _)| id == edition)?;
    Some((shop, item))
}

pub(crate) fn currency_balance(state: &mut PlayerState, edition: &str) -> i64 {
    let (shop, _) = some_or!(shop_currency(edition), return 0);
    ShopCoin::new(shop, ["activity", ACTIVITY_TYPE, edition, "coin"]).balance(state)
}

pub(crate) fn sync_currency(state: &mut PlayerState, edition: &str) -> RuleResult {
    let (shop, item) = shop_currency(edition).or_internal("狂欢夜集市期次无效")?;
    credit_edition(state, edition, shop, item, 0)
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
) -> impl Iterator<Item = RuleResult<Activity>> + '_ {
    let list = root(package)
        .and_then(|root| root.table("Activity"))
        .and_then(|table| table.list("TypeAct38SideData"));
    list.into_iter().flat_map(List::records).filter_map(move |entry| {
        let id = entry.str("Key")?;
        let basic = package.activity_info(id)?;
        let (start, end, reward_end) = ActivityWindow::from_fields(basic)?.bounds();
        if !(start..=reward_end).contains(&now)
            || package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?)? != ACTIVITY_TYPE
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
    package.root(TABLE)
}

pub(super) fn firework(package: &Package) -> Option<Record<'_>> {
    root(package)?.table("FireworkData")
}

struct Plate {
    id: String,
    orientations: Vec<Mask>,
}

pub(super) struct Plates {
    groups: Vec<Vec<Plate>>,
}

// 内容包只给样片和日程。按 PRTS《揭幕者们/筹委会委托》r433984 核对覆盖范围，
// 每题用一组 (样片 SortId, 旋转下标) 生成题面，提交时仍接受其他可行组合。
const PUZZLE_LAYOUTS: [&[(usize, usize)]; 20] = [
    &[(1, 3), (2, 1), (2, 3), (3, 1), (4, 0), (4, 1)],
    &[(1, 0), (3, 2), (4, 1), (4, 3)],
    &[(1, 1), (1, 3), (3, 0), (4, 1), (5, 1)],
    &[(1, 3), (2, 2), (5, 1), (6, 3)],
    &[(1, 0), (1, 2), (3, 0), (3, 2), (4, 0), (4, 1)],
    &[(1, 0), (1, 2), (2, 2), (3, 2), (4, 0)],
    &[(1, 1), (1, 3), (2, 1), (3, 0), (5, 0)],
    &[(1, 3), (2, 2), (3, 1), (4, 2), (5, 2)],
    &[(1, 0), (1, 1), (1, 3), (2, 0), (2, 1), (3, 2)],
    &[(1, 1), (1, 3), (2, 1), (2, 2), (3, 1), (4, 1)],
    &[(1, 1), (2, 0), (3, 2), (5, 1)],
    &[(2, 0), (3, 1), (3, 3), (4, 2)],
    &[(2, 0), (4, 1), (4, 3)],
    &[(1, 0), (2, 1), (3, 3), (4, 3)],
    &[(1, 1), (1, 3), (2, 1), (2, 3), (4, 0)],
    &[(1, 0), (2, 0), (2, 2), (4, 1), (5, 1), (5, 3)],
    &[(1, 3), (2, 1), (3, 0), (5, 0), (5, 2)],
    &[(2, 1), (2, 3), (3, 0), (4, 1), (5, 0)],
    &[(1, 1), (1, 3), (4, 0), (5, 1), (5, 3)],
    &[(1, 0), (2, 2), (3, 2), (5, 0), (6, 0), (6, 1)],
];

impl Plates {
    pub fn load(package: &Package) -> RuleResult<Self> {
        let invalid = || RuleError::internal("烟花样片配置缺失或无效");
        let rows = firework(package)
            .and_then(|firework| firework.list("PlateData"))
            .ok_or_else(invalid)?;
        let mut groups = Vec::new();
        for entry in rows.records() {
            let row = entry.table("Value").ok_or_else(invalid)?;
            if row.require_bool("IsCraft")? {
                continue;
            }
            let sort_id = row.i64("SortId").ok_or_else(invalid)?;
            if sort_id == 1 {
                groups.push(Vec::new());
            }
            let group = groups.last_mut().ok_or_else(invalid)?;
            if sort_id != group.len() as i64 + 1 {
                return Err(invalid());
            }
            let id = row.str("PlateId").ok_or_else(invalid)?;
            let contents = row.list("PlateContents").ok_or_else(invalid)?;
            let orientations: Vec<_> = contents.records()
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
            group.push(Plate {
                id: id.to_owned(),
                orientations,
            });
        }
        Ok(Self { groups })
    }

    pub fn board(&self, order: usize) -> RuleResult<Board> {
        let invalid = || RuleError::internal(format!("烟花委托样片配置无效：{order}"));
        let plates = self.groups.get(order - 1).ok_or_else(invalid)?;
        let layout = *PUZZLE_LAYOUTS.get(order - 1).ok_or_else(invalid)?;
        let mut target = Mask::default();
        for &(sort_id, idx) in layout {
            let plate = plates.get(sort_id - 1).ok_or_else(invalid)?;
            target.0 |= plate.orientations.get(idx).ok_or_else(invalid)?.0;
        }
        Ok(Board {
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
            slots: layout.len(),
            hints: layout.len().div_ceil(2),
        })
    }
}
