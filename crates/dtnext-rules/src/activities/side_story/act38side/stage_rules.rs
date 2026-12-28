//! Firework progression and stage-specific rules, not workshop controls.

pub mod battle {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use super::super::{ORIGINAL, RERUN, RETRO, content, edition_at};

    const STAGE_PREFIX: &str = "act38side_";
    pub(in super::super) const TRUST_BONUS: [&str; 4] = [
        "char_1038_whitw2",
        "char_4026_vulpis",
        "char_1502_crosly",
        "char_4155_talr",
    ];

    crate::activities::shared::sidestory::story_stages! {
        STAGE_PREFIX, RETRO;
        active: |pkg, now| edition_at(pkg, now, false),
        entries: ["act38side_st01", "act38side_ex01", "act38side_s01", "act38side_sp01"],
        favor: TRUST_BONUS,
    }

    pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
        drops.authored_edition_currency(round, STAGE_PREFIX, content::CURRENCIES, || {
            (STAGES.active_id)(round.package, round.started_at)
        });
    }
}

pub mod content {
    use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
    use crate::activities::shared::window::ActivityWindow;
    use std::collections::BTreeMap;
    use dtnext_rules_core::prelude::*;
    use dtnext_data::List;
    use crate::activities::shared::currency::ShopCoin;
    use super::super::{Board, Cell, Mask, PlateSlot, ACTIVITY_TYPE, ORIGINAL, RERUN};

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

    pub(in super::super) struct Activity {
        pub id: String,
        pub end: i64,
        pub reward_count: i64,
        pub puzzles: BTreeMap<String, Schedule>,
    }

    pub(in super::super) struct Schedule {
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

    pub(in super::super) fn activities(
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

    pub(in super::super) fn firework(package: &Package) -> Option<Record<'_>> {
        root(package)?.table("FireworkData")
    }

    struct Plate {
        id: String,
        orientations: Vec<Mask>,
    }

    pub(in super::super) struct Plates {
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
}

pub mod progress {
    use std::collections::BTreeMap;
    use dtnext_rules_core::prelude::*;
    use serde::Deserialize;
    use super::super::{battle, content::Schedule, sync_currency, PlateSlot, ACTIVITY_TYPE};

    const LOCKED: i64 = 0;
    const OPEN: i64 = 1;
    const COMPLETE: i64 = 2;
    const PUZZLES: &str = "fireworkPuzzleDict";
    const STATUS: &str = "puzzleStatus";
    const HINTS: &str = "solutionList";

    pub(in super::super) struct FireworkProgress<'a> {
        state: &'a mut PlayerState,
        edition: &'a str,
    }

    #[derive(Default)]
    pub(in super::super) struct RevealedHints {
        pub slots: Vec<PlateSlot>,
        rows: Vec<Value>,
    }

    fn puzzle_field<'a>(edition: &'a str, puzzle: &'a str, field: &'a str) -> [&'a str; 6] {
        ["activity", ACTIVITY_TYPE, edition, PUZZLES, puzzle, field]
    }

    impl<'a> FireworkProgress<'a> {
        pub fn new(state: &'a mut PlayerState, edition: &'a str) -> Self {
            Self { state, edition }
        }

        pub fn initialize(
            &mut self,
            schedules: &BTreeMap<String, Schedule>,
            now: i64,
            unlocked: bool,
        ) -> RuleResult {
            let puzzles = ["activity", ACTIVITY_TYPE, self.edition, PUZZLES];
            let edition = &puzzles[..3];
            if self.state.object_row(edition).is_none_or(|value| value.is_null()) {
                self.state
                    .set_value(edition, json!({"coin": 0, "fireworkPuzzleDict": {}}))?;
            } else if self
                .state
                .object_row(&puzzles)
                .is_some_and(|value| value.is_null())
            {
                self.state.set_value(&puzzles, json!({}))?;
            }
            self.state.set_value(
                &["activity", ACTIVITY_TYPE, self.edition, "favorList"],
                json!(battle::TRUST_BONUS),
            )?;
            sync_currency(self.state, self.edition)?;
            for (id, schedule) in schedules {
                let status = puzzle_field(self.edition, id, STATUS);
                let puzzle = &status[..5];
                let open = unlocked && schedule.start <= now;
                if self.state.object_row(puzzle).is_none_or(|value| value.is_null()) {
                    let status = if open { OPEN } else { LOCKED };
                    self.state
                        .set_value(puzzle, json!({"puzzleStatus": status, "solutionList": []}))?;
                } else if open && self.state.get_i64(&status).unwrap_or(LOCKED) == LOCKED {
                    self.state.set_i64(&status, OPEN)?;
                }
            }
            Ok(())
        }

        // 2.7.91 从未完成委托的 solutionList 计算已揭示样片；追加时保留原有样片的扩展字段。
        pub fn hints(&mut self, puzzle: &str) -> RevealedHints {
            let Some(Value::Array(rows)) = self.state.get(&puzzle_field(self.edition, puzzle, HINTS))
            else {
                return RevealedHints::default();
            };
            match rows.iter().map(PlateSlot::deserialize).collect() {
                Ok(slots) => RevealedHints { slots, rows },
                Err(_) => RevealedHints::default(),
            }
        }

        pub fn reveal(&mut self, puzzle: &str, mut shown: RevealedHints, slot: &PlateSlot) -> RuleResult {
            shown.rows.push(json!(slot));
            self.state.set_value(
                &puzzle_field(self.edition, puzzle, HINTS),
                Value::Array(shown.rows),
            )?;
            Ok(())
        }

        pub fn is_complete(&mut self, puzzle: &str) -> bool {
            self.state
                .get_i64(&puzzle_field(self.edition, puzzle, STATUS))
                == Some(COMPLETE)
        }

        pub fn complete(&mut self, puzzle: &str) -> RuleResult {
            self.state
                .set_value(&puzzle_field(self.edition, puzzle, HINTS), json!([]))?;
            self.state
                .set_i64(&puzzle_field(self.edition, puzzle, STATUS), COMPLETE)?;
            Ok(())
        }

        pub fn completed_count(&mut self) -> i64 {
            self.state.object_rows(&["activity", ACTIVITY_TYPE, self.edition, PUZZLES])
                .into_iter().flatten()
                .filter(|(_, row)| row.get_i64(STATUS) == Some(COMPLETE))
                .count() as i64
        }
    }
}
