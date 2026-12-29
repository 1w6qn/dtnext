mod maxed;
mod operators;
mod owned;
mod skills;
mod stats;

pub(crate) use owned::owned_operators;
pub use skills::Skill;

pub(crate) use stats::favor;
use crate::source::read_file;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record, resources::sha256};
use dtnext_rules_core::{
    character::{self, ProfileRef},
    equipment, favor::family,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Native combat clock; all later comparisons use integer frames, not wall time.
pub const FPS: u32 = 30;
pub fn period(base: f32, speed: f32) -> Result<u32> {
    ensure!(
        base.is_finite() && speed.is_finite() && base > 0. && base <= 600. && speed > 0.,
        "invalid_attack_interval"
    );
    Ok(((base * (100. * FPS as f32) / speed.clamp(10., 600.)).round() as u32).max(1))
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Physical,
    Arts,
    Heal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: String,
    pub phase: u8,
    pub level: u16,
    #[serde(default)]
    pub skill_level: Option<u8>,
    /// One-based data slot. Omitted in the original S1-only format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<u8>,
    /// Zero-based owned potential upgrades, not the displayed rank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub potential_rank: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<Module>,
    /// Whole favor points, not the displayed percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favor_points: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub id: String,
    pub level: u8,
}

pub enum Roster {
    MaxBase,
    Maxed,
    Selected(Vec<Member>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Income {
    pub amount: i32,
    pub first: u32,
    pub every: u32,
    pub skill_level: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct Operator {
    pub member: Member,
    pub name: String,
    pub kind: String,
    pub profession: u32,
    pub tile: u8,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub cost: i32,
    pub block: u8,
    pub interval: u32,
    pub base_attack_time: f32,
    pub attack_speed: f32,
    pub effect: Effect,
    pub hits: u8,
    pub air: bool,
    pub air_first: bool,
    pub aoe: bool,
    pub range: Vec<(i16, i16)>,
    pub income: Option<Income>,
    pub skill: Option<Skill>,
    pub traits: Traits,
    pub taunt: i32,
}
pub struct OperatorPool {
    pub ops: Vec<Operator>,
    pub omitted: BTreeMap<String, String>,
    pub hash: String,
    pub max_base: bool,
    pub maxed: bool,
}

#[derive(Deserialize)]
struct Range {
    grids: Vec<Offset>,
}
#[derive(Deserialize)]
struct Offset {
    row: i16,
    col: i16,
}

#[derive(Clone, Debug, Serialize)]
pub struct Traits {
    pub non_blocked: f32,
    pub kill_dp: i32,
    pub hits: u8,
    pub aftershock: f32,
    pub drone: Option<Drone>,
    pub distant_heal: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Drone {
    pub initial: f32,
    pub step: f32,
    pub max: f32,
    pub stacks: u8,
}
impl Traits {
    fn load(row: Record<'_>, m: &Member) -> Result<Self> {
        let kind = row.str("SubProfessionId").context("missing_archetype")?;
        let mut vars = BTreeMap::new();
        if let Some(t) = row.table("Trait") {
            for c in t.records("Candidates") {
                if c.i64("RequiredPotentialRank").unwrap_or_default()
                    > i64::from(m.potential_rank.unwrap_or(0))
                {
                    continue;
                }
                if let Some(u) = c.table("UnlockCondition") {
                    let req = (
                        u.i64("Phase").unwrap_or_default(),
                        u.i64("Level").unwrap_or_default(),
                    );
                    if req > (i64::from(m.phase), i64::from(m.level)) {
                        continue;
                    }
                }
                for kv in c.records("Blackboard") {
                    if let Some(key) = kv.str("Key") {
                        vars.insert(key, kv.f32("Value").unwrap_or_default());
                    }
                }
            }
        }
        let n = |key: &str| -> Result<f32> {
            let v = *vars.get(key).context("missing_trait_value")?;
            ensure!(
                v.is_finite() && (0.0..=64.).contains(&v),
                "invalid_trait_value"
            );
            Ok(v)
        };
        let mut t = Self {
            non_blocked: 1.,
            kill_dp: 0,
            hits: 1,
            aftershock: 0.,
            drone: None,
            distant_heal: 1.,
        };
        match kind {
            "lord" | "instructor" => t.non_blocked = n("atk_scale")?,
            "sword" => t.hits = 2,
            "charger" => t.kill_dp = n("cost")? as i32,
            "bombarder" => t.aftershock = n("attack@append_atk_scale")?,
            "healer" => t.distant_heal = n("heal_scale")?,
            "funnel" => {
                t.drone = Some(Drone {
                    initial: n("init_atk_scale")?,
                    step: n("delta_atk_scale")?,
                    max: n("max_atk_scale")?,
                    stacks: n("max_stack_cnt")? as u8,
                })
            }
            _ => {}
        }
        Ok(t)
    }
}
