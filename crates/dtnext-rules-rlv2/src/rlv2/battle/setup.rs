use crate::rlv2::runtime::pending::EventKind;
use super::super::*;
use dtnext_rules_core::prelude::*;

/// A local battle attempt is scoped to an actual visit. Event indices and wire battle
/// IDs identify messages; neither can affect the board, dice, chest, or reward draws.
pub(in crate::rlv2) struct InstanceKey {
    random: crate::rlv2::random::RunRandom,
    key: String,
}

impl InstanceKey {
    pub(in crate::rlv2) fn reserve(state: &mut PlayerState, theme: &str, visit: &str) -> RuleResult<Self> {
        let random = crate::rlv2::random::RunRandom::load(state)?;
        let place = format!("{theme}/{visit}");
        let path = &["rlv2", "run", "battleAttempts", place.as_str()];
        let ordinal = crate::ext::ext_get_i64(state, path).unwrap_or(0).checked_add(1)
            .or_internal("该访问的战斗序号已用尽")?;
        crate::ext::ext_set_i64(state, path, ordinal)?;
        Ok(Self { random, key: format!("{place}/{ordinal}") })
    }
    pub(in crate::rlv2) fn scope(&self) -> &str { &self.key }
    pub(in crate::rlv2) fn battle(&self, stage: &str, draw: &str) -> u64 {
        self.random.derive(crate::rlv2::random::RngDomain::Battle, &[&self.key, stage, draw])
    }
    pub(in crate::rlv2) fn reward(&self, stage: &str, draw: &str) -> u64 {
        self.random.derive(crate::rlv2::random::RngDomain::Reward, &[&self.key, stage, draw])
    }
    pub(in crate::rlv2) fn dice(&self, stage: &str) -> i64 {
        self.random.derive(crate::rlv2::random::RngDomain::Dice, &[&self.key, stage, "battle"]) as i64
    }
    pub(in crate::rlv2) fn install(&self, snapshot: &mut Value, stage: &str) {
        snapshot["businessKey"] = json!(self.key);
        snapshot["rewardSeed"] = json!(self.random.derive(crate::rlv2::random::RngDomain::Reward, &[&self.key, stage]));
    }
}

pub(in crate::rlv2) fn reward_subject(snapshot: &Value) -> &str {
    snapshot.field_str("businessKey").or_else(|| snapshot.field_str("battleId")).unwrap_or("")
}

/// One active battle record for moved, queued, and grid-started encounters.
/// The optional queued hunt marker stays in its original private field.
pub(in crate::rlv2) struct Start<'a> {
    pub id: &'a str,
    pub scope: &'a InstanceKey,
    pub event: &'a crate::rlv2::runtime::pending::EventId,
    pub stage: &'a str,
    pub zone: i64,
    pub node: &'a str,
    pub x: i64,
    pub y: i64,
    pub now: i64,
}

impl Start<'_> {
    pub(in crate::rlv2) fn save(&self, state: &mut PlayerState, hunt_mark: Option<bool>) -> RuleResult {
        let mut snapshot = json!({
            "battleId":self.id,"stage":self.stage,"zone":self.zone,
            "position":{"x":self.x,"y":self.y},"node":self.node,"ts":self.now,
        });
        snapshot["eventId"] = json!(self.event.as_str());
        snapshot["origin"] = json!(if hunt_mark.is_some() { "queued" } else { "map" });
        self.scope.install(&mut snapshot, self.stage);
        if let Some(mark) = hunt_mark {
            snapshot["huntMark"] = json!(mark);
        }
        crate::ext::ext_set(state, &["rlv2", "battle"], snapshot)?;
        Ok(())
    }
}

pub(in crate::rlv2) struct Loadout {
    pub dice: Value,
    pub boxes: Value,
    pub temporary_chars: Vec<Value>,
    pub sanity: i64,
    pub runes: Vec<Value>,
}

impl Loadout {
    pub(in crate::rlv2) fn moved(self, seq: i64) -> Value {
        pending_event(
            EventKind::Battle,
            seq,
            json!({"battle":{
                "state":1, "chestCnt":0, "goldTrapCnt":0, "diceRoll":self.dice,
                "boxInfo":self.boxes, "tmpChar":self.temporary_chars, "sanity":self.sanity,
                "unKeepBuff":self.runes,
            }}),
        )
    }

    pub(in crate::rlv2) fn complete_queued(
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

pub(in crate::rlv2) struct FailureProtection {
    slot: String,
    hp: i64,
}

impl FailureProtection {
    pub(in crate::rlv2) fn at(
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

    pub(in crate::rlv2) fn consume(self, state: &mut PlayerState, player: &mut Value) -> RuleResult<i64> {
        let before = player["property"]["hp"]["current"].i64_or_zero();
        add_hp(player, "current", self.hp);
        clamp_hp_current(player);
        crate::rlv2::common::RelicSlot(&self.slot).mark_used(state)?;
        Ok(player["property"]["hp"]["current"].i64_or_zero().saturating_sub(before).max(0))
    }
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(in crate::rlv2) enum VictoryRule {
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
    pub(in crate::rlv2) fn victory(self, outcome: &BattleOutcome) -> bool {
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

pub(in crate::rlv2) mod chests {
    use crate::rlv2::*;
    use dtnext_rules_core::prelude::*;

    const TYPE_FIELDS: [&str; 3] = ["NormBoxTrapId", "RareBoxTrapId", "BadBoxTrapId"];

    pub(in crate::rlv2) fn chest_traps<'a>(detail: &Record<'a>) -> [Option<&'a str>; 3] {
        let constants = detail.table("GameConst");
        TYPE_FIELDS.map(|field| constants.as_ref().and_then(|row| row.nonempty_str(field)))
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct ChestRules {
        type_weights: [usize; 3],
        guaranteed_count: usize,
    }

    pub(in crate::rlv2) fn decode_chests(row: &serde_json::Value) -> RuleResult<ChestRules> {
        let rules: ChestRules = serde_json::from_value(row.clone())
            .map_err(|e| RuleError::internal(format!("集成战略本地宝箱配置无效：{e}")))?;
        let total = rules
            .type_weights
            .into_iter()
            .try_fold(0usize, usize::checked_add);
        RuleError::internal_if(
            total.is_none_or(|sum| sum == 0) || !(1..=32).contains(&rules.guaranteed_count),
            "集成战略本地宝箱数量或权重无效",
        )?;
        Ok(rules)
    }


    pub(in crate::rlv2) fn roll_chests(
        rules: &ChestRules,
        detail: &Record<'_>,
        stage: &str,
        rng: &mut SeededRng,
        boost: f64,
        guaranteed: bool,
    ) -> RuleResult<Value> {
        if detail.table("GameConst").is_none() {
            return Ok(json!({}));
        }
        let traps = chest_traps(detail);
        let slots = detail
            .dict_record("Stages", stage)
            .and_then(|row| row.list("BoxProb"));
        // The package specifies slot rates and trap IDs, not the type weights or
        // the fixed count used by our already-supported guaranteed-chest modes.
        let count = if guaranteed {
            rules.guaranteed_count
        } else {
            slots.as_ref().map_or(0, |slots| {
                (0..slots.len())
                    .filter(|&i| {
                        slots
                            .f64(i)
                            .is_some_and(|p| rng_chance(rng, (p * boost).min(1.0)))
                    })
                    .count()
            })
        };
        let mut boxes = Map::new();
        let total = rules.type_weights.iter().sum();
        for _ in 0..count {
            let mut roll = rng_below(rng, total);
            let trap = traps.into_iter()
                .zip(rules.type_weights)
                .find_map(|(trap, weight)| {
                    if roll < weight {
                        Some(trap)
                    } else {
                        roll -= weight;
                        None
                    }
                })
                .expect("validated chest weights");
            if let Some(id) = trap {
                let amount = boxes.get(id).and_then(Value::as_i64).unwrap_or(0);
                boxes.insert(id.into(), json!(amount + 1));
            }
        }
        Ok(Value::Object(boxes))
    }
}
