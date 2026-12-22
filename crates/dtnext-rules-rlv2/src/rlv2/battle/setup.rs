use super::super::*;
use dtnext_rules_core::prelude::*;

/// One active battle record for moved, queued, and grid-started encounters.
/// The optional queued hunt marker stays in its original private field.
pub(super) struct Start<'a> {
    pub id: &'a str,
    pub stage: &'a str,
    pub zone: i64,
    pub node: &'a str,
    pub x: i64,
    pub y: i64,
    pub now: i64,
}

impl Start<'_> {
    pub(super) fn save(&self, state: &mut PlayerState, hunt_mark: Option<bool>) -> RuleResult {
        let mut snapshot = json!({
            "battleId":self.id,"stage":self.stage,"zone":self.zone,
            "position":{"x":self.x,"y":self.y},"node":self.node,"ts":self.now,
        });
        if let Some(mark) = hunt_mark {
            snapshot["huntMark"] = json!(mark);
        }
        crate::ext::ext_set(state, &["rlv2", "battle"], snapshot)?;
        Ok(())
    }
}

pub(super) struct Loadout {
    pub dice: Value,
    pub boxes: Value,
    pub temporary_chars: Vec<Value>,
    pub sanity: i64,
    pub runes: Vec<Value>,
}

impl Loadout {
    pub(super) fn moved(self, seq: i64) -> Value {
        pending_event(
            "BATTLE",
            seq,
            json!({"battle":{
                "state":1, "chestCnt":0, "goldTrapCnt":0, "diceRoll":self.dice,
                "boxInfo":self.boxes, "tmpChar":self.temporary_chars, "sanity":self.sanity,
                "unKeepBuff":self.runes,
            }}),
        )
    }

    pub(super) fn complete_queued(
        battle: &mut Map<String, Value>,
        default_runes: impl FnOnce() -> Vec<Value>,
    ) {
        // Already authored encounter fields and their position must survive
        // activation. Only supply the original defaults for missing keys.
        for (key, value) in [
            ("chestCnt", json!(0)),
            ("goldTrapCnt", json!(0)),
            ("diceRoll", json!([])),
            ("boxInfo", json!({})),
            ("tmpChar", json!([])),
            ("sanity", json!(0)),
        ] {
            battle.entry(key.to_owned()).or_insert(value);
        }
        battle
            .entry("unKeepBuff".to_owned())
            .or_insert_with(|| json!(default_runes()));
    }
}

#[derive(Clone, Copy)]
pub(super) enum VictoryRule {
    Reported {
        requires_played_out: bool,
    },
    Perfect,
    Duel {
        accept_unreported_perfect: bool,
        require_reported_victory: bool,
    },
}

impl VictoryRule {
    pub(super) fn victory(self, outcome: &BattleOutcome) -> bool {
        match self {
            Self::Reported {
                requires_played_out,
            } => outcome.victory() && (!requires_played_out || outcome.played_out()),
            Self::Perfect => outcome.played_out() && outcome.perfect(),
            Self::Duel {
                accept_unreported_perfect,
                require_reported_victory,
            } => {
                outcome.played_out()
                    && (outcome.duel.won()
                        || accept_unreported_perfect
                            && outcome.duel.is_unreported()
                            && outcome.perfect())
                    && (!require_reported_victory || outcome.victory())
            }
        }
    }
}
