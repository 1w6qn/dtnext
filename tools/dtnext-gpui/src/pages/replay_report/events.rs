//! Timeline entries are a projection, never a reconstructed battle.
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Deploy,
    Skill,
    Death,
    Leak,
    Retreat,
    Other,
}

impl Kind {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Deploy => "部署",
            Self::Skill => "开技",
            Self::Death => "倒地",
            Self::Leak => "漏怪",
            Self::Retreat => "撤退",
            Self::Other => "其他记录",
        }
    }

    fn parse(row: &Value) -> Self {
        match row["type"].as_str() {
            Some("deploy" | "tokenDeploy" | "stageDeploy") => Self::Deploy,
            Some("skill" | "activate") => Self::Skill,
            Some("death" | "die" | "down" | "operatorDeath") => Self::Death,
            Some("leak" | "missedEnemy" | "enemyLeak") => Self::Leak,
            Some("retreat" | "tokenRetreat") => Self::Retreat,
            _ => match row["op"].as_i64() {
                Some(0) => Self::Deploy,
                Some(1) => Self::Retreat,
                Some(2) => Self::Skill,
                _ => Self::Other,
            },
        }
    }
}

#[derive(Serialize)]
pub(super) struct Event {
    pub time_ms: u64,
    pub kind: Kind,
    pub actor: String,
    pub tile: Option<(i64, i64)>,
    pub facing: Option<&'static str>,
}
impl Event {
    pub(super) fn caption(&self) -> String {
        let tile = self
            .tile
            .map_or_else(String::new, |(r, c)| format!(" ({r}, {c})"));
        format!(
            "{} · {} {}{tile} {}",
            clock(self.time_ms),
            self.kind.title(),
            self.actor,
            self.facing.unwrap_or_default()
        )
    }
}

pub(super) fn clock(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

#[derive(Serialize)]
pub(super) struct Events {
    format: &'static str,
    pub stage: String,
    pub events: Vec<Event>,
    pub duration_ms: u64,
    pub omitted: usize,
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(96).collect()
}
fn millis(seconds: f64) -> Option<u64> {
    (0.0..=86400.0)
        .contains(&seconds)
        .then(|| (1000. * seconds).round() as u64)
}

impl Events {
    pub(super) fn parse(report: &Value) -> Option<Self> {
        let journal = report.get("journal").unwrap_or(report);
        let raw = journal["logs"].as_array();
        let saved = report["format"] == "dtnext-event-timeline-v1";
        let plan = &report["plan"];
        let modeled = plan.is_object() && report["client_verified"] == false;
        if raw.is_none()
            && !modeled
            && !saved
            && !report["actions"].is_array()
            && !report["operations"].is_array()
        {
            return None;
        }
        let stage = journal["metadata"]["stageId"]
            .as_str()
            .or_else(|| report["stageId"].as_str())
            .or_else(|| report["stage"].as_str())
            .unwrap_or("关卡未知");
        let fps = report["frames_per_second"]
            .as_u64()
            .filter(|f| (1..=240).contains(f));
        let mut items = Self {
            format: "dtnext-event-timeline-v1",
            stage: short(stage),
            events: vec![],
            duration_ms: 0,
            omitted: if saved {
                report["omitted"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0)
            } else {
                0
            },
        };
        let mut append = |row: &Value, kind: Kind| {
            if items.events.len() >= 32768 {
                items.omitted = items.omitted.saturating_add(1);
                return;
            }
            let ms = if saved {
                row["time_ms"].as_u64().filter(|n| *n <= 86400000)
            } else if modeled {
                row["tick"]
                    .as_u64()
                    .zip(fps)
                    .and_then(|(t, f)| millis(t as f64 / f as f64))
            } else {
                row["at"]
                    .as_f64()
                    .or_else(|| row["timestamp"].as_f64())
                    .and_then(millis)
            };
            let Some(time_ms) = ms else {
                items.omitted = items.omitted.saturating_add(1);
                return;
            };
            let actor = row["name"]
                .as_str()
                .or_else(|| row["charId"].as_str())
                .or_else(|| row["signiture"]["charId"].as_str())
                .or_else(|| row["signature"]["charId"].as_str())
                .or_else(|| row["operator"].as_str())
                .or_else(|| row["actor"].as_str())
                .unwrap_or("");
            let pos = row.get("pos").unwrap_or(row);
            let tile = pos["row"]
                .as_i64()
                .zip(pos["col"].as_i64())
                .or_else(|| row["tile"][0].as_i64().zip(row["tile"][1].as_i64()));
            let dir = row.get("direction").unwrap_or(&row["facing"]);
            let facing = match (dir.as_str(), dir.as_i64()) {
                (Some("up" | "↑"), _) | (_, Some(0)) => Some("↑"),
                (Some("right" | "→"), _) | (_, Some(1)) => Some("→"),
                (Some("down" | "↓"), _) | (_, Some(2)) => Some("↓"),
                (Some("left" | "←"), _) | (_, Some(3)) => Some("←"),
                _ => None,
            };
            items.events.push(Event {
                time_ms,
                kind,
                actor: short(actor),
                tile,
                facing,
            });
        };
        if modeled {
            for (data, kind) in [
                (&plan["observation"]["committed"], Kind::Deploy),
                (&plan["actions"], Kind::Deploy),
                (&plan["observation"]["skills"], Kind::Skill),
                (&plan["skills"], Kind::Skill),
            ] {
                for row in data.as_array().into_iter().flatten() {
                    append(row, kind);
                }
            }
            for (key, kind) in [("first_leak", Kind::Leak), ("first_death", Kind::Death)] {
                if plan["outcome"][key].is_object() {
                    append(&plan["outcome"][key], kind);
                }
            }
            items.duration_ms = plan["outcome"]["tick"]
                .as_u64()
                .zip(fps)
                .and_then(|(t, f)| millis(t as f64 / f as f64))
                .unwrap_or_default();
        } else if saved {
            for row in report["events"].as_array()? {
                let kind = match row["kind"].as_str() {
                    Some("deploy") => Kind::Deploy,
                    Some("skill") => Kind::Skill,
                    Some("death") => Kind::Death,
                    Some("leak") => Kind::Leak,
                    Some("retreat") => Kind::Retreat,
                    _ => Kind::Other,
                };
                append(row, kind);
            }
            items.duration_ms = report["duration_ms"]
                .as_u64()
                .filter(|n| *n <= 86400000)
                .unwrap_or(0);
        } else {
            let actions = raw
                .or_else(|| report["actions"].as_array())
                .or_else(|| report["operations"].as_array())?;
            for row in actions {
                append(row, Kind::parse(row));
            }
            for row in report["events"].as_array().into_iter().flatten() {
                append(row, Kind::parse(row));
            }
        }
        items.events.sort_by_key(|item| item.time_ms);
        items.duration_ms = items
            .duration_ms
            .max(items.events.last().map_or(0, |e| e.time_ms));
        Some(items)
    }
}
