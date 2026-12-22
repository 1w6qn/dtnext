//! Firework progression and stage-specific rules, not workshop controls.

pub mod battle {
    use crate::battle::activity::{DropRound, Drops};
    use dtnext_rules_core::prelude::*;
    use super::super::{ORIGINAL, RERUN, RETRO, content, edition_at, entry_unlocked, shop_currency};
    use crate::activities::shared::sidestory::battle as side_battle;
    use crate::activities::shared::sidestory::Archive;

    const STAGE_PREFIX: &str = "act38side_";
    pub(in super::super) const TRUST_BONUS: [&str; 4] = [
        "char_1038_whitw2",
        "char_4026_vulpis",
        "char_1502_crosly",
        "char_4155_talr",
    ];

    crate::activities::shared::sidestory::story_stages! {
        STAGE_PREFIX, [ORIGINAL, RERUN], Archive::ListedStage(RETRO);
        active: |pkg, now| edition_at(pkg, now, false),
        entered: entry_unlocked,
        allowed: |state, _, archived| !archived || dtnext_rules_core::activity::retro::block_open(state, RETRO),
        entries: ["act38side_st01", "act38side_ex01", "act38side_s01", "act38side_sp01"],
        favor: TRUST_BONUS,
    }

    pub(crate) fn adjust_drops(
        DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
        drops: &mut Drops,
    ) {
        if !stage.stage_id.starts_with(STAGE_PREFIX) { return; }
        side_battle::clear_currency(&mut drops.first, &mut drops.normal, content::is_currency);
        let edition = some_or!(edition_at(package, started_at, false), return);
        let (_, coin) = some_or!(shop_currency(edition), return);
        drops.authored_currency(package, edition, &stage.stage_id, rank, coin);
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

    pub(in super::super) fn is_currency(id: &str) -> bool {
        matches!(id, ORIGINAL_COIN | RERUN_COIN)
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
            let basic = package.record(TABLE, "BasicInfo", id)?;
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
        package.root_record(TABLE, "clz_Torappu_ActivityTable")
    }

    pub(in super::super) fn firework(package: &Package) -> Option<Record<'_>> {
        root(package)?.table("FireworkData")
    }

    struct Plate {
        id: String,
        orientations: Vec<Mask>,
    }

    pub(in super::super) struct Plates {
        all: Vec<Plate>,
    }

    impl Plates {
        pub fn load(package: &Package) -> RuleResult<Self> {
            let invalid = || RuleError::internal("烟花样片配置缺失或无效");
            let rows = firework(package)
                .and_then(|firework| firework.list("PlateData"))
                .ok_or_else(invalid)?;
            let mut all = Vec::new();
            for entry in rows.records() {
                let row = entry.table("Value").ok_or_else(invalid)?;
                if row.bool("IsCraft").unwrap_or(false) {
                    continue;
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

        /// 内容包只有委托日程和样片，服务器以现有样片组合出可解的本地题面。
        pub fn board(&self, order: usize) -> Board {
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
            if self.state.get(edition).is_none_or(|value| value.is_null()) {
                self.state
                    .set_value(edition, json!({"coin": 0, "fireworkPuzzleDict": {}}))?;
            } else if self
                .state
                .get(&puzzles)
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
                if self.state.get(puzzle).is_none_or(|value| value.is_null()) {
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
            let Some(Value::Object(puzzles)) =
                self.state
                    .get(&["activity", ACTIVITY_TYPE, self.edition, PUZZLES])
            else {
                return 0;
            };
            puzzles
                .values()
                .filter(|row| row[STATUS].as_i64() == Some(COMPLETE))
                .count() as i64
        }
    }
}
