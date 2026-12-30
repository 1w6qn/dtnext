pub(crate) mod bard;
mod conditional;
pub(crate) mod deploy_talents;
pub(crate) mod doll;
pub(crate) mod hunter;
mod maxed;
mod operators;
pub(crate) use operators::Attributes as FrameAttributes;
mod owned;
mod shadow;
mod skills;
mod specialties;
mod stats;
mod talents;
pub(crate) mod timing;
mod trials;
mod windows;

pub use conditional::{ArtsDebuff, ExtraArts, HealingOverTime, Training};
pub use doll::Doll;
pub(crate) use owned::owned_operators;
pub use shadow::{Shadow, ShadowCast};
pub use skills::{ChargeKind, Skill};

impl ChargeKind {
    pub(crate) fn counts(self) -> (u32, u32) {
        match self {
            Self::Hit { initial, required } | Self::Hurt { initial, required } => {
                (initial, required)
            }
        }
    }
    pub(crate) fn amounts(&mut self) -> (&mut u32, &mut u32) {
        match self {
            Self::Hit { initial, required } | Self::Hurt { initial, required } => {
                (initial, required)
            }
        }
    }
}
pub(crate) use trials::skill_trials;

use crate::source::read_file;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record, resources::sha256};
use dtnext_rules_core::{
    character::{self, ProfileRef},
    equipment,
    favor::family,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub(crate) use stats::{equivalent_points, favor};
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
    None,
    Physical,
    Arts,
    Heal,
}

impl Effect {
    pub(crate) fn support(self) -> bool {
        matches!(self, Self::None | Self::Heal)
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) predefined_key: Option<String>,
    pub name: String,
    pub kind: String,
    pub profession: u32,
    pub tile: u8,
    pub(crate) position: u8,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub cost: i32,
    pub respawn_frames: Option<u32>,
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
    pub skill_id: Option<String>,
    pub skill: Option<Skill>,
    pub traits: Traits,
    pub taunt: i32,
    pub gaps: Vec<String>,
    pub(crate) talents: talents::Bonuses,
}
pub struct OperatorPool {
    pub ops: Vec<Operator>,
    pub omitted: BTreeMap<String, String>,
    pub hash: String,
    pub max_base: bool,
    pub maxed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SkillTrial {
    pub id: String,
    pub slot: Option<usize>,
    pub skill_id: Option<String>,
    pub skill_level: Option<u8>,
    pub member: Option<Member>,
    pub skill: Option<Skill>,
    pub income: Option<Income>,
    pub gaps: Vec<String>,
    pub reason: Option<String>,
}

#[derive(Deserialize)]
struct Range {
    grids: Vec<Offset>,
}
impl Range {
    fn offsets(&self, include_origin: bool) -> Result<Vec<(i16, i16)>> {
        let mut cells: BTreeSet<_> = self.grids.iter().map(|o| (o.row, o.col)).collect();
        if include_origin {
            cells.insert((0, 0));
        }
        ensure!(!cells.is_empty(), "empty_range");
        ensure!(
            cells.len() <= 256
                && cells
                    .iter()
                    .all(|(r, c)| r.unsigned_abs() <= 128 && c.unsigned_abs() <= 128),
            "invalid_range"
        );
        Ok(cells.into_iter().collect())
    }
}
#[derive(Deserialize)]
struct Offset {
    row: i16,
    col: i16,
}

#[derive(Clone, Debug, Serialize)]
pub struct Traits {
    pub(crate) deploy: deploy_talents::PassiveEffects,
    pub(crate) specialty: specialties::Specialty,
    pub(crate) jump_range: Option<Vec<(i16, i16)>>,
    pub(crate) bard: Option<bard::Bard>,
    pub(crate) geek_loss: Option<f32>,
    pub(crate) hunter: Option<hunter::Hunter>,
    pub doll: Option<Doll>,
    pub flying_guard: Option<FlyingGuard>,
    pub flight_block_radius: Option<f32>,
    pub non_blocked: f32,
    pub sluggish: u32,
    pub kill_dp: i32,
    pub hits: u8,
    pub aftershock: f32,
    pub aftershocks: u8,
    pub physical_dealt: f32,
    pub physical_taken: f32,
    pub mass_arts: Option<MassArts>,
    pub air_damage: f32,
    pub blocked_damage: f32,
    pub primary_damage: f32,
    pub afterimage: Option<Afterimage>,
    pub shadow: Option<Shadow>,
    pub last_stand: Option<LastStand>,
    pub training: Option<Training>,
    pub health_aura: Option<(f32, f32)>,
    pub healing_over_time: Option<HealingOverTime>,
    pub extra_arts: Option<ExtraArts>,
    pub arts_debuff: Option<ArtsDebuff>,
    pub necrosis_ratio: f32,
    pub deploy_buff: Option<(u8, f32, f32)>,
    pub drone: Option<Drone>,
    pub distant_heal: f32,
    pub unhealable: bool,
    pub self_heal: i32,
    pub free_slot: bool,
    pub refund_paid: bool,
    pub upkeep: Option<(u32, i32)>,
    pub near_damage: Option<(Vec<(i16, i16)>, f32)>,
    pub defense_penetration: i32,
    pub skill_heal_scale: f32,
    pub splash_scale: Option<f32>,
    pub all_targets: bool,
    pub strike_proc: Option<AttackProc>,
    pub physical_dodge: f32,
    pub arts_dodge: f32,
    pub speed_above_half: f32,
    pub regen_ratio: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct FlyingGuard {
    pub block: u8,
    pub damage_taken: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct MassArts {
    pub threshold: i32,
    pub light: f32,
    pub heavy: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Afterimage {
    pub prob: f32,
    pub scale: f32,
    pub radius: f32,
    pub stun: u32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct LastStand {
    pub threshold: f32,
    pub heal: f32,
    pub floor: f32,
    pub duration: u32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct AttackProc {
    pub prob: f32,
    pub scale: f32,
    pub enemy_attack: f32,
    pub duration: u32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Drone {
    pub initial: f32,
    pub step: f32,
    pub max: f32,
    pub stacks: u8,
}
fn description(mut text: &str) -> String {
    let mut out = String::new();
    while let Some((before, rest)) = text.split_once('<') {
        out.push_str(before);
        let Some((tag, after)) = rest.split_once('>') else {
            return String::new();
        };
        text = if tag == "@ba.talpu" {
            let Some((_, after)) = after.split_once("</>") else {
                return String::new();
            };
            after
        } else {
            after
        };
    }
    out.push_str(text);
    out
}

fn blackboard(row: Record<'_>) -> Option<BTreeMap<&str, f32>> {
    let mut vars = BTreeMap::new();
    for arg in row.records("Blackboard") {
        let value = arg.f32("Value")?;
        if !value.is_finite()
            || arg.nonempty_str("ValueStr").is_some()
            || vars.insert(arg.nonempty_str("Key")?, value).is_some()
        {
            return None;
        }
    }
    Some(vars)
}

impl Traits {
    fn load(
        kind: &str,
        text: &str,
        passive: &talents::Passives<'_>,
        block: u8,
        ranges: &BTreeMap<String, Range>,
        gaps: &mut Vec<String>,
    ) -> Result<(Self, u8)> {
        let data = passive.trait_data;
        let specialty = specialties::load(kind, text, passive, gaps)?;
        let mut vars = match data {
            _ if matches!(
                kind,
                "incantationmedic"
                    | "phalanx"
                    | "fortress"
                    | "librator"
                    | "mystic"
                    | "chain"
                    | "chainhealer"
                    | "geek"
                    | "hunter"
                    | "dollkeeper"
            ) =>
            {
                BTreeMap::new()
            }
            Some(row) => blackboard(row).unwrap_or_else(|| {
                gaps.push(format!("trait:{kind}:parameters"));
                BTreeMap::new()
            }),
            None => BTreeMap::new(),
        };
        if kind == "skywalker"
            && data
                .and_then(|d| d.nonempty_str("OverrideDescripton"))
                .is_some_and(|v| description(v) == text)
            && vars.get("height_offset").is_some_and(|&v| v > 0.)
        {
            // 起飞时的模型高度偏移不改变地面普攻的目标或阻挡。
            vars.remove("height_offset");
        }
        let mut n = |key: &str| -> Result<f32> {
            let v = vars
                .remove(key)
                .with_context(|| format!("missing_trait_value:{key}"))?;
            ensure!(v >= 0., "invalid_trait_value");
            Ok(v)
        };
        let mut t = Self {
            deploy: passive.deploy,
            specialty,
            jump_range: (kind == "chainhealer")
                .then(|| {
                    ranges
                        .get("x-4")
                        .context("missing_chain_heal_range")?
                        .offsets(false)
                })
                .transpose()?,
            bard: None,
            geek_loss: None,
            hunter: None,
            doll: None,
            flying_guard: passive.flying_guard,
            flight_block_radius: passive.flight_block_radius,
            non_blocked: 1.,
            sluggish: specialty.chain.map_or(0, |c| c.sluggish),
            kill_dp: 0,
            hits: 1,
            aftershock: 0.,
            aftershocks: 0,
            physical_dealt: passive.physical_dealt.unwrap_or(1.),
            physical_taken: passive.physical_taken.unwrap_or(1.),
            mass_arts: passive.mass_arts,
            air_damage: passive.air_damage.unwrap_or(1.),
            blocked_damage: specialty.blocked_scale.unwrap_or(1.)
                * passive.blocked_damage.unwrap_or(1.),
            primary_damage: passive.primary_damage.unwrap_or(1.),
            afterimage: passive.afterimage,
            shadow: passive.shadow.clone(),
            last_stand: passive.last_stand,
            training: passive.training,
            health_aura: passive.health_aura,
            healing_over_time: passive.healing_over_time,
            extra_arts: passive.extra_arts,
            arts_debuff: passive.arts_debuff,
            necrosis_ratio: passive.necrosis_ratio,
            deploy_buff: passive.deploy_buff,
            drone: None,
            distant_heal: 1.,
            unhealable: matches!(kind, "musha" | "unyield" | "reaper"),
            self_heal: 0,
            free_slot: text.contains("不受部署数量限制"),
            refund_paid: kind == "charger"
                && data
                    .and_then(|row| row.str("OverrideDescripton"))
                    .is_some_and(|desc| description(desc).contains("撤退时返还该次部署费用")),
            upkeep: None,
            near_damage: None,
            defense_penetration: passive.defense_penetration,
            skill_heal_scale: 1.,
            splash_scale: None,
            all_targets: matches!(kind, "reaper" | "blastcaster" | "stalker" | "reaperrange"),
            strike_proc: passive.strike_proc,
            physical_dodge: passive.physical_dodge,
            arts_dodge: passive.arts_dodge,
            speed_above_half: passive.speed_above_half,
            regen_ratio: passive.regen_ratio,
        };
        let mut targets = passive.targets.unwrap_or(match kind {
            "centurion" | "crusher" | "pusher" => block.max(1),
            "ringhealer" => 3,
            _ => 1,
        });
        match kind {
            "slower" => t.sluggish = crate::stage::frames(n("sluggish")?)?,
            "lord" | "instructor" => t.non_blocked = n("atk_scale")?,
            "sword" => t.hits = 2,
            "charger" => t.kill_dp = n("cost")? as i32,
            "bombarder" => {
                t.aftershock = n("attack@append_atk_scale")?;
                t.aftershocks = match (
                    vars.remove("attack@times"),
                    vars.remove("attack@enable_third_attack"),
                ) {
                    (None, None | Some(0.)) | (Some(2.), None) => 1,
                    (None, Some(1.)) | (Some(3.), None) => 2,
                    _ => {
                        gaps.push("trait:bombarder:aftershocks".into());
                        1
                    }
                };
            }
            "healer" => t.distant_heal = n("heal_scale")?,
            "blessing" => {
                t.skill_heal_scale = n("heal_scale")?;
                match (
                    vars.remove("attack@max_target"),
                    vars.remove("attack@max_target_heal"),
                ) {
                    (None, None) => {}
                    (Some(attack), Some(heal))
                        if attack == heal
                            && attack.fract() == 0.
                            && (1.0..=16.).contains(&attack) =>
                    {
                        targets = attack as u8;
                    }
                    _ => gaps.push("trait:blessing:targets".into()),
                }
            }
            "stalker" => {
                let p = n("prob")?;
                ensure!(p <= 1., "invalid_trait_value:prob");
                t.physical_dodge += (1. - t.physical_dodge) * p;
                t.arts_dodge += (1. - t.arts_dodge) * p;
            }
            "merchant" => {
                let interval = crate::stage::frames(n("interval")?)?;
                let cost = -vars.remove("cost").context("missing_trait_value:cost")?;
                ensure!(
                    interval > 0 && cost.fract() == 0. && cost > 0. && cost < i32::MAX as f32,
                    "invalid_upkeep"
                );
                t.upkeep = Some((interval, cost as i32));
            }
            "reaperrange" => {
                let near = data
                    .and_then(|row| row.nonempty_str("RangeId"))
                    .and_then(|id| ranges.get(id))
                    .context("missing_trait_range:reaperrange")?;
                t.near_damage = Some((near.offsets(false)?, n("atk_scale")?));
            }
            "musha" | "reaper" => t.self_heal = n("value")? as i32,
            "hammer" => {
                ensure!(
                    n("attack@ability_range_radius")? == 1.,
                    "unsupported_archetype:hammer:radius"
                );
                t.splash_scale = Some(n("attack@atk_scale_2")?);
            }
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
        for key in vars.into_keys() {
            gaps.push(format!("trait:{kind}:{key}"));
        }
        Ok((t, targets))
    }
}
