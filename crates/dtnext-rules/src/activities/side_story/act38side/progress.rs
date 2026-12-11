use std::collections::BTreeMap;

use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{battle, content::Schedule, sync_currency, PlateSlot, ACTIVITY_TYPE};
use crate::RuleError;

const LOCKED: i64 = 0;
const OPEN: i64 = 1;
const COMPLETE: i64 = 2;
const PUZZLES: &str = "fireworkPuzzleDict";
const STATUS: &str = "puzzleStatus";
const HINTS: &str = "solutionList";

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
        schedules: &BTreeMap<String, Schedule>,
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
