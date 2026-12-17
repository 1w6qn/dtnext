//! Read-only, client-visible projection for the desktop run inspector.
use serde_json::{Value, json};

use super::event_kind as kind;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use dtnext_state::PlayerState;

const JOURNEY_LIMIT: usize = 180;
pub const JOURNEY: &[&str] = &["rlv2", "journey"];

/// A bounded, typed list of *observed* actions, never unchosen options, RNG,
/// battle reports, source-account details or the private map.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start, Move, EnterBattle, Victory, Defeat, Reward, Event, Branch, Dice,
    Shop, Zone, RecruitSet, Recruit, Temporary, Assist, Band, Relic, LostRelic,
    Leave, Finish,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    number: u64,
    at: i64,
    kind: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    point: Option<(i64, i64, i64)>,
}

#[derive(Serialize, Deserialize)]
struct Journey {
    theme: String,
    start: i64,
    package: String,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    ended: bool,
    entries: VecDeque<Entry>,
}

fn token(id: &str) -> bool {
    !id.is_empty() && id.len() <= 120 &&
        id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

impl Journey {
    fn belongs_to(&self, game: &Value) -> bool {
        game["theme"].as_str() == Some(self.theme.as_str())
            && game["start"].as_i64() == Some(self.start)
    }
}

pub fn project_with_journey(current: &Value, stored: Option<Value>, package: Option<&str>) -> Value {
    let mut view = project(current);
    let Some(data) = stored else { return view; };
    let Ok(mut log) = serde_json::from_value::<Journey>(data) else {
        view["journeyStatus"] = json!("invalid");
        return view;
    };
    let active = view["active"] == true;
    if !token(&log.theme) || log.entries.len() > JOURNEY_LIMIT
        || log.package.len() != 64 || !log.package.bytes().all(|b| b.is_ascii_hexdigit())
        || (active && (!log.belongs_to(&current["game"]) || log.ended))
        || (!active && !log.ended)
    {
        view["journeyStatus"] = json!("mismatch");
        return view;
    }
    view["journeyStatus"] = json!(match package {
        Some(hash) if hash != log.package => "versionMismatch",
        Some(_) if !log.partial => "matched",
        Some(_) => "partial",
        None => "offline",
    });
    // Deserializing the fixed shape and serializing it again is intentional.
    // Never splice an untrusted dnExt object into the public projection.
    log.entries.retain(|entry| entry.item.as_deref().map_or(true, token));
    view["journey"] = json!({
        "theme":log.theme, "partial":log.partial, "ended":log.ended,
        "package":&log.package[..12], "entries":log.entries,
    });
    if !serde_json::to_vec(&view).is_ok_and(|bytes| bytes.len() <= MAX_BYTES) {
        view["journey"] = Value::Null;
        view["journeyStatus"] = json!("tooLarge");
    }
    view
}


const MAX_BYTES: usize = 240 * 1024;

type Point = (i64, i64, i64);
fn point(row: &Value) -> Option<Point> {
    let (x, y) = position(&row["position"])?;
    Some((row["zone"].as_i64().filter(|z| *z > 0)?, x, y))
}

/// Snapshot only visible identities and positions, not options, inventory
/// payloads or the hidden map. Stored inside the same staged request as the
/// successful transition; a rejected or rolled-back request leaves no entry.
#[derive(Default)]
pub struct Observation {
    game: Value,
    at: Option<Point>,
    trace: Vec<Point>,
    relics: BTreeMap<String, String>,
    operators: BTreeMap<String, (String, Action)>,
}

impl Observation {
    pub fn capture(state: &mut PlayerState) -> Self {
        let game = state.get(&["rlv2", "current", "game"]).unwrap_or_default();
        if !game["theme"].is_string() { return Self::default(); }
        let cursor = state.get(&["rlv2", "current", "player", "cursor"]).unwrap_or_default();
        let trace = state.get(&["rlv2", "current", "player", "trace"]).unwrap_or_default();
        let relics = state.get(&["rlv2", "current", "inventory", "relic"]).unwrap_or_default();
        let operators = state.get(&["rlv2", "current", "troop", "chars"]).unwrap_or_default();
        Self {
            game, at: point(&cursor),
            trace: trace.as_array().into_iter().flatten().filter_map(point).collect(),
            relics: relics.as_object().into_iter().flatten().filter_map(|(key, row)| {
                Some((key.clone(), row["id"].as_str().filter(|s| token(s))?.to_owned()))
            }).collect(),
            operators: operators.as_object().into_iter().flatten().filter_map(|(key, row)| {
                let id = row["charId"].as_str().filter(|s| token(s))?;
                let kind = match row["type"].as_str() {
                    Some("FREE" | "THIRD" | "THIRD_LOW") => Action::Temporary,
                    Some("ASSIST") => Action::Assist,
                    _ => Action::Recruit,
                };
                Some((key.clone(), (id.to_owned(), kind)))
            }).collect(),
        }
    }

    pub fn record(self, state: &mut PlayerState, package: &str, now: i64, action: Action,
                  selected: Option<&str>) -> Result<(), crate::RuleError> {
        let after = Self::capture(state);
        let ended = !after.game["theme"].is_string();
        let game = if ended { &self.game } else { &after.game };
        let (Some(theme), Some(start)) = (game["theme"].as_str().filter(|v| token(v)),
                                           game["start"].as_i64()) else { return Ok(()); };
        let mut log = if action == Action::Start {
            Journey::new(theme, start, package, false)
        } else if let Some(stored) = crate::ext::ext_get(state, JOURNEY) {
            // A read-only journal must never block a player from abandoning or
            // settling a run after changing packages. Do not mix identities.
            let Ok(log) = serde_json::from_value::<Journey>(stored) else { return Ok(()); };
            if log.ended || log.package != package || !log.belongs_to(game) {
                return Ok(());
            }
            log
        } else {
            // Backfill only the public trace for an older run. No invented
            // acquisition times, events or seed provenance.
            let mut log = Journey::new(theme, start, package, true);
            for &p in self.trace.iter().rev().take(JOURNEY_LIMIT).rev() {
                log.push(0, Action::Move, None, Some(p));
            }
            log
        };
        log.ended = ended;
        let at = if ended { self.at } else { after.at };
        let selected = selected.filter(|id| token(id));
        let mut moved = false;
        if !ended && after.trace.starts_with(&self.trace) {
            for &p in after.trace.iter().skip(self.trace.len()) {
                log.push(now, Action::Move, None, Some(p));
                moved = true;
            }
        }
        if !matches!(action, Action::Recruit | Action::Assist | Action::Band)
            && !(moved && action == Action::Move)
        {
            log.push(now, action, selected, at);
        }
        if !ended {
            for (slot, id) in &self.relics {
                if after.relics.get(slot) != Some(id) {
                    log.push(now, Action::LostRelic, Some(id), at);
                }
            }
            for (slot, id) in &after.relics {
                if self.relics.get(slot) != Some(id) {
                    let kind = if action == Action::Band && id.contains("_band_") {
                        Action::Band
                    } else { Action::Relic };
                    log.push(now, kind, Some(id), at);
                }
            }
            for (slot, (id, kind)) in &after.operators {
                if self.operators.get(slot).map(|(old, _)| old) != Some(id) {
                    log.push(now, *kind, Some(id), at);
                }
            }
        }
        crate::ext::ext_write(state, JOURNEY, &log)?;
        Ok(())
    }
}

impl Journey {
    fn new(theme: &str, start: i64, package: &str, partial: bool) -> Self {
        Self { theme: theme.to_owned(), start, package: package.to_owned(),
               partial, ended: false, entries: VecDeque::new() }
    }

    fn push(&mut self, at: i64, kind: Action, item: Option<&str>, point: Option<Point>) {
        let number = self.entries.back().map_or(1, |last| last.number.saturating_add(1));
        self.entries.push_back(Entry { number, at, kind, item: item.map(str::to_owned), point });
        while self.entries.len() > JOURNEY_LIMIT {
            self.entries.pop_front();
            self.partial = true;
        }
    }
}

fn label(raw: &Value) -> Option<&str> {
    raw.as_str().filter(|s| !s.is_empty() && s.len() <= 160)
}

fn position(raw: &Value) -> Option<(i64, i64)> {
    let x = raw["x"].as_i64()?;
    let y = raw["y"].as_i64()?;
    ((-512..=512).contains(&x) && (-512..=512).contains(&y)).then_some((x, y))
}

/// Returns only the public map, never the private truth map, pending event payloads or seeds.
pub fn project(current: &Value) -> Value {
    let game = &current["game"];
    let Some(theme) = label(&game["theme"]) else {
        return json!({"active": false});
    };
    let player = &current["player"];
    let cursor = &player["cursor"];
    let current_zone = cursor["zone"].as_i64().filter(|id| *id > 0);
    let current_pos = position(&cursor["position"]);
    let visited: std::collections::BTreeSet<_> = player["trace"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["zone"].as_i64()?, position(&row["position"])?)))
        .collect();
    let mut zones = Vec::new();
    let mut node_count = 0;
    let mut limited = false;
    if let Some(map) = current["map"]["zones"].as_object() {
        let mut stored: Vec<_> = map
            .iter()
            .filter_map(|(key, zone)| Some((key.parse::<i64>().ok()?, zone)))
            .collect();
        // Preserve the current floor if a malformed/oversized save needs clipping.
        stored.sort_by_key(|(key, _)| (Some(*key) != current_zone, *key));
        limited |= stored.len() > 24;
        for (key, zone) in stored.into_iter().take(24) {
            let mut nodes = Vec::new();
            if let Some(raw_nodes) = zone["nodes"].as_object() {
                for node in raw_nodes.values() {
                    if node_count == 768 {
                        limited = true;
                        break;
                    }
                    let Some((x, y)) = position(&node["pos"]) else {
                        continue;
                    };
                    let here = current_zone == Some(key) && current_pos == Some((x, y));
                    let seen = here || visited.contains(&(key, (x, y)));
                    let fog = node["visibility"].as_i64().unwrap_or(0);
                    let raw_kind = node["type"].as_i64().unwrap_or(kind::UNKNOWN);
                    let hidden = fog != 0 || raw_kind == kind::UNKNOWN;
                    let edges = node["next"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|edge| {
                            let (x, y) = position(edge)?;
                            Some(json!({"x":x,"y":y,"key":edge["key"].as_bool().unwrap_or(false)}))
                        })
                        .take(12)
                        .collect::<Vec<_>>();
                    nodes.push(json!({
                        "x":x, "y":y, "kind":if hidden {kind::UNKNOWN} else {raw_kind},
                        "stage":if hidden {None} else {label(&node["stage"])},
                        "hidden":hidden, "battleFog":hidden && fog == 2,
                        "end":!hidden && node["zone_end"].as_bool().unwrap_or(false),
                        "current":here, "visited":seen, "next":edges,
                    }));
                    node_count += 1;
                }
            }
            zones.push((
                key,
                json!({
                    "key":key, "id":label(&zone["id"]), "index":zone["index"].as_i64(),
                    "special":zone["type"].as_str()==Some("SP"),
                    "nodes":nodes
                }),
            ));
        }
    }
    zones.sort_by_key(|(key, _)| *key);
    let zones: Vec<_> = zones.into_iter().map(|(_, zone)| zone).collect();
    let property = &player["property"];
    let hide_hp = property["hpShowState"]
        .as_str()
        .or_else(|| player["hpShowState"].as_str())
        .is_some_and(|status| status != "NORMAL");
    let state = if current["record"]["brief"].is_object() {
        Some("ENDING")
    } else {
        label(&player["state"])
    };
    let projection = json!({
        "active":true, "theme":theme, "mode":label(&game["mode"]),
        "grade":game["modeGrade"].as_i64(), "state":state,
        "currentZone":current_zone, "level":property["level"].as_i64(),
        "atEntrance":current_zone.is_some() && cursor["position"].is_null(),
        "canPlan":state == Some("WAIT_MOVE")
            && player["pending"].as_array().is_some_and(Vec::is_empty),
        "hp":if hide_hp {None} else {property["hp"]["current"].as_i64()},
        "maxHp":if hide_hp {None} else {property["hp"]["max"].as_i64()},
        "gold":property["gold"].as_i64(), "shield":property["shield"].as_i64(),
        "hope":property["population"]["max"].as_i64(), "usedHope":property["population"]["cost"].as_i64(),
        "capacity":property["capacity"].as_i64(),
        "operators":current["troop"]["chars"].as_object().map(|rows| rows.len()),
        "relics":current["inventory"]["relic"].as_object().map(|rows| rows.len()),
        "steps":current["module"]["gridZone"]["stepRemain"].as_i64(),
        "zones":zones, "limited":limited,
    });
    if serde_json::to_vec(&projection).is_ok_and(|bytes| bytes.len() <= MAX_BYTES) {
        projection
    } else {
        let mut info = projection;
        info["zones"] = json!([]);
        info["limited"] = json!(true);
        info
    }
}
