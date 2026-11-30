//! Regulation's normal, fixed wave schedule. This is not a combat engine.
use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::RuleError;

pub(super) const ROUND_COUNT: u8 = 3;
pub(super) const DATA_COMMIT: &str = "6f63c14e27b847ef74b53b00fe51fc322b3cd7ff";

pub(super) struct WaveSchedule {
    rounds: Vec<Wave>,
}

struct Wave {
    routes: Vec<Value>,
    spawns: Vec<Spawn>,
}

struct Spawn {
    enemy: String,
    level: u8,
    route: usize,
    seconds: f64,
    flight: bool,
}

impl WaveSchedule {
    pub(super) fn new(levels: &[Value]) -> Result<Self, RuleError> {
        if levels.len() != usize::from(ROUND_COUNT) {
            return Err(invalid("expected three source levels"));
        }
        let mut rounds = Vec::new();
        for level in levels {
            let routes = array(&level["routes"])?;
            let refs = array(&level["enemyDbRefs"])?;
            let waves = array(&level["waves"])?;
            if waves.len() != 1 {
                return Err(invalid("expected exactly one fixed wave"));
            }
            let fragments = array(&waves[0]["fragments"])?;
            if fragments.len() != 1 {
                return Err(invalid("multi-fragment transitions are not supported"));
            }
            let delay = seconds(&waves[0]["preDelay"])? + seconds(&fragments[0]["preDelay"])?;
            let mut spawns = Vec::new();
            for action in array(&fragments[0]["actions"])? {
                if action["actionType"] != "SPAWN"
                    || action["managedByScheduler"] != true
                    || action["isUnharmfulAndAlwaysCountAsKilled"] != false
                    || action["randomType"] != "ALWAYS"
                    || action["refreshType"] != "ALWAYS"
                    || !action["hiddenGroup"].is_null()
                    || !action["randomSpawnGroupKey"].is_null()
                    || !action["randomSpawnGroupPackKey"].is_null()
                {
                    return Err(invalid("conditional or non-SPAWN action"));
                }
                let key = action["key"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalid("missing enemy key"))?;
                let mut matching = refs.iter().filter(|row| row["id"] == key);
                let reference = matching
                    .next()
                    .filter(|row| row["useDb"] == true && row["overwrittenData"].is_null())
                    .ok_or_else(|| invalid("missing or overridden enemy reference"))?;
                if matching.next().is_some() {
                    return Err(invalid("duplicate enemy reference"));
                }
                let enemy_level = reference["level"]
                    .as_u64()
                    .and_then(|x| u8::try_from(x).ok())
                    .ok_or_else(|| invalid("invalid enemy level"))?;
                let route = action["routeIndex"]
                    .as_u64()
                    .and_then(|x| usize::try_from(x).ok())
                    .filter(|index| *index < routes.len())
                    .ok_or_else(|| invalid("invalid route index"))?;
                let flight = match routes[route]["motionMode"].as_str() {
                    Some("FLY") => true,
                    Some("WALK") => false,
                    _ => return Err(invalid("unknown route motion mode")),
                };
                let count = action["count"]
                    .as_u64()
                    .filter(|&n| (1..=255).contains(&n))
                    .ok_or_else(|| invalid("invalid spawn count"))?;
                if spawns.len() + count as usize > 1024 {
                    return Err(invalid("too many spawns"));
                }
                let start = delay + seconds(&action["preDelay"])?;
                let interval = seconds(&action["interval"])?;
                // IDs follow action order, then index within the group. They are lab IDs,
                // not an assertion about native runtime entity IDs.
                for offset in 0..count {
                    spawns.push(Spawn {
                        enemy: key.to_owned(),
                        level: enemy_level,
                        route,
                        seconds: start + interval * offset as f64,
                        flight,
                    });
                }
            }
            if spawns.is_empty() {
                return Err(invalid("empty wave"));
            }
            rounds.push(Wave {
                routes: routes.to_vec(),
                spawns,
            });
        }
        Ok(Self { rounds })
    }

    pub(super) fn count(&self, round: u8) -> usize {
        self.rounds[usize::from(round - 1)].spawns.len()
    }

    pub(super) fn routes(&self, round: u8) -> &[Value] {
        &self.rounds[usize::from(round - 1)].routes
    }

    pub(super) fn spawns(&self, round: u8) -> Vec<Value> {
        self.rounds[usize::from(round - 1)]
            .spawns
            .iter()
            .enumerate()
            .map(|(index, row)| {
                json!({"id":index + 1,"enemyKey":row.enemy,"level":row.level,"routeIndex":row.route,
                "spawnSeconds":row.seconds,"flying":row.flight})
            })
            .collect()
    }

    pub(super) fn report(&self, round: u8, request: &Value) -> Result<usize, RuleError> {
        let count = self.count(round);
        let defeated = array(&request["defeated"])?;
        let escaped = array(&request["escaped"])?;
        let mut unique = BTreeSet::new();
        if defeated.len() + escaped.len() != count
            || defeated.iter().chain(escaped).any(|id| {
                id.as_u64()
                    .and_then(|id| usize::try_from(id).ok())
                    .is_none_or(|id| !(1..=count).contains(&id) || !unique.insert(id))
            })
        {
            return Err(invalid(
                "each issued enemy must be uniquely defeated or escaped",
            ));
        }
        Ok(escaped.len())
    }
}

fn array(value: &Value) -> Result<&[Value], RuleError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("array required"))
}

fn seconds(value: &Value) -> Result<f64, RuleError> {
    value
        .as_f64()
        .filter(|s| (0.0..=600.0).contains(s))
        .ok_or_else(|| invalid("invalid spawn time"))
}

fn invalid(reason: &str) -> RuleError {
    RuleError::bad_request(format!("规程训练波次无效：{reason}"))
}
