use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Right,
    Up,
    Left,
    Down,
}

impl Direction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Right => "右",
            Self::Up => "上",
            Self::Left => "左",
            Self::Down => "下",
        }
    }

    pub fn from_report(value: &Value) -> Option<Self> {
        value.as_str()?;
        Self::deserialize(value).ok()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionKind<'a> {
    Deploy,
    Skill,
    Retreat,
    TokenDeploy,
    TokenRetreat,
    StageDeploy,
    Other(&'a str),
}

pub fn stage_card_name(id: &str) -> Option<&'static str> {
    match id {
        "trap_001_crate" => Some("障碍物"),
        "trap_049_candle" => Some("骑士之徽"),
        "trap_012_mine" => Some("干扰地雷"),
        "trap_006_antidr" => Some("干扰装置"),
        "trap_087_allady" => Some("阿勒黛的卫护"),
        _ => None,
    }
}

pub struct ReportAction<'a> {
    pub at: f64,
    pub kind: ActionKind<'a>,
    pub name: Option<&'a str>,
    pub tile: Option<(i64, i64)>,
    pub facing: Option<&'a str>,
    pub skill_name: Option<&'a str>,
}

impl<'a> ReportAction<'a> {
    pub fn read(raw: &'a Value) -> Self {
        let kind = match raw["type"].as_str().unwrap_or("—") {
            "deploy" => ActionKind::Deploy,
            "skill" => ActionKind::Skill,
            "retreat" => ActionKind::Retreat,
            "tokenDeploy" => ActionKind::TokenDeploy,
            "tokenRetreat" => ActionKind::TokenRetreat,
            "stageDeploy" => ActionKind::StageDeploy,
            other => ActionKind::Other(other),
        };
        let id = raw["charId"].as_str();
        let name = raw["name"].as_str().or_else(|| {
            id.and_then(stage_card_name)
                .filter(|_| matches!(kind, ActionKind::StageDeploy))
                .or(id)
        });
        Self {
            at: raw["at"].as_f64().unwrap_or_default(),
            kind,
            name,
            tile: raw["row"].as_i64().zip(raw["col"].as_i64()),
            facing: raw["facing"]
                .as_str()
                .or_else(|| Direction::from_report(&raw["direction"]).map(Direction::label)),
            skill_name: raw["skillName"].as_str(),
        }
    }
}
