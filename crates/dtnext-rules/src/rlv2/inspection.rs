//! Read-only, client-visible projection for the desktop run inspector.
use serde_json::{Value, json};

use super::event_kind as kind;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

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
