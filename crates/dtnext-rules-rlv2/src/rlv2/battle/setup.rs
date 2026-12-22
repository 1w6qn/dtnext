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

pub(super) struct FailureProtection {
    slot: String,
    hp: i64,
}

impl FailureProtection {
    pub(super) fn at(
        pkg: &Package, detail: &Record<'_>, current: &Value, theme: &str,
        stage: &str, node: Option<&Value>, exclude_leaders: bool,
    ) -> Option<Self> {
        let node = node?;
        if node.field_bool("zone_end") == Some(true)
            || exclude_leaders && (node["type"].i64_or_zero() & 4 != 0
                || detail.dict_record("Stages", stage).is_some_and(|row| row.i64_or_zero("IsBoss") != 0))
        {
            return None;
        }
        // Use the same stable held-slot order as other collectibles. The
        // package specifies neither a higher-HP preference nor a shared charge.
        content::active_relic_buffs(pkg, current, theme).find_map(|(slot, buffs)| {
            let hp = buffs.iter().filter(|buff| buff.key == "battle_fail_protect")
                .filter_map(|buff| buff.num("hp")).find(|hp| {
                    hp.is_finite() && hp.fract() == 0.0 && *hp > 0.0 && *hp <= f64::from(i32::MAX)
                })?;
            Some(Self { slot: slot.to_owned(), hp: hp as i64 })
        })
    }

    pub(super) fn consume(self, state: &mut PlayerState, player: &mut Value) -> RuleResult<i64> {
        let before = player["property"]["hp"]["current"].i64_or_zero();
        add_hp(player, "current", self.hp);
        clamp_hp_current(player);
        state.set_value(&["rlv2", "current", "inventory", "relic", &self.slot, "used"], json!(true))?;
        Ok(player["property"]["hp"]["current"].i64_or_zero().saturating_sub(before).max(0))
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
