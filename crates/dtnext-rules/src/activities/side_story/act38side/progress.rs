use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    battle,
    content::{first_puzzle_spec, Activity, FirstPuzzleSpec, Plates, Schedule},
    sync_currency, PlateSlot, ACTIVITY_TYPE,
};
use crate::RuleError;

const LOCKED: i64 = 0;
const OPEN: i64 = 1;
const COMPLETE: i64 = 2;
const PUZZLES: &str = "fireworkPuzzleDict";
const STATUS: &str = "puzzleStatus";
const HINTS: &str = "solutionList";
const FIRST_PUZZLE_BOARD_REV: i64 = 1;

fn board_revision_path<'a>(edition: &'a str, puzzle: &'a str) -> [&'a str; 4] {
    ["firework", "commissionBoardRevision", edition, puzzle]
}

pub(super) struct FireworkProgress<'a> {
    state: &'a mut PlayerState,
    edition: &'a str,
}

#[derive(Default)]
pub(super) struct RevealedHints {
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
        package: &Package,
        activity: &Activity,
        now: i64,
        unlocked: bool,
    ) -> Result<(), RuleError> {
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
        for (id, schedule) in &activity.puzzles {
            let status = puzzle_field(self.edition, id, STATUS);
            let puzzle = &status[..5];
            let open = unlocked && schedule.start <= now;
            let existing = self.state.get(puzzle);
            if existing.as_ref().is_none_or(|value| value.is_null()) {
                let status = if open { OPEN } else { LOCKED };
                // 已存在的题行可能用旧版展示过或发过提示，不能补写新版本。
                if existing.is_none()
                    && activity.reward_count == 5
                    && first_puzzle_spec(self.edition, id, schedule).is_some_and(|spec| {
                        Plates::load(package)
                            .is_ok_and(|plates| plates.first_puzzle_board(spec).is_some())
                    })
                {
                    crate::ext::ext_set_i64(
                        self.state,
                        &board_revision_path(self.edition, id),
                        FIRST_PUZZLE_BOARD_REV,
                    )?;
                }
                self.state
                    .set_value(puzzle, json!({"puzzleStatus": status, "solutionList": []}))?;
            } else if open && self.state.get_i64(&status).unwrap_or(LOCKED) == LOCKED {
                self.state.set_i64(&status, OPEN)?;
            }
        }
        Ok(())
    }

    pub fn verified_first_puzzle_spec(
        &mut self,
        puzzle: &str,
        schedule: &Schedule,
    ) -> Option<&'static FirstPuzzleSpec> {
        let spec = first_puzzle_spec(self.edition, puzzle, schedule)?;
        (crate::ext::ext_get_i64(self.state, &board_revision_path(self.edition, puzzle))
            == Some(FIRST_PUZZLE_BOARD_REV))
            .then_some(spec)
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

    pub fn reveal(
        &mut self,
        puzzle: &str,
        mut shown: RevealedHints,
        slot: &PlateSlot,
    ) -> Result<(), RuleError> {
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

    pub fn complete(&mut self, puzzle: &str) -> Result<(), RuleError> {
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
