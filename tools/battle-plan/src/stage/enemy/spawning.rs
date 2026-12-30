use super::{Definition, frames};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Quota {
    pub threshold: u32,
    pub count: u32,
    pub limit: u32,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Spawning {
    Tree,
    DiscardedShell,
    DropShell {
        child: &'static str,
        defense_delta: i32,
        speed_delta: f32,
        check_period: u32,
        duration: u32,
    },
    GroundHit {
        child: &'static str,
    },
    Fractal {
        child: &'static str,
        // 普攻蓄满后下一击发动，受击则在达到阈值的那次发动。
        attack: Quota,
        damage: Option<Quota>,
        lifetime: Option<u32>,
    },
    Hangar {
        child: &'static str,
        // 仅弩手在首次攻击前施法，时长不代表派遣延时。
        cast: Option<u32>,
        defense: Option<&'static str>,
        hp_ratio: Option<f32>,
        move_speed: Option<f32>,
    },
    Synut {
        interval: u32,
        damage: f32,
        erosion_ratio: f32,
    },
    Drone {
        lifetime: u32,
        defense_down: Option<f32>,
        duration: Option<u32>,
        defense_bonus: Option<f32>,
        regen: Option<f32>,
    },
}

impl Spawning {
    pub(crate) fn children(self) -> impl Iterator<Item = &'static str> {
        match self {
            Self::DropShell { child, .. }
            | Self::GroundHit { child }
            | Self::Fractal { child, .. } => [Some(child), None],
            Self::Hangar { child, defense, .. } => [Some(child), defense],
            Self::Tree | Self::DiscardedShell | Self::Synut { .. } | Self::Drone { .. } => {
                [None, None]
            }
        }
        .into_iter()
        .flatten()
    }
}

fn amount(n: f32) -> Result<u32> {
    ensure!(
        n > 0. && n < u32::MAX as f32 && n.fract() == 0.,
        "invalid_summon_count"
    );
    Ok(n as u32)
}

fn duration(seconds: f32) -> Result<u32> {
    let ticks = frames(seconds)?;
    ensure!(ticks > 0, "invalid_summon_duration");
    Ok(ticks)
}

fn skill_value(skill: Record<'_>, name: &str) -> Result<f32> {
    let mut rows = skill
        .records("Blackboard")
        .filter(|v| v.str("Key") == Some(name));
    let value = rows
        .next()
        .filter(|v| v.nonempty_str("ValueStr").is_none())
        .and_then(|v| v.f32("Value"))
        .with_context(|| format!("missing_summon_skill_value:{name}"))?;
    ensure!(rows.next().is_none(), "duplicate_summon_skill_value:{name}");
    Ok(value)
}

fn fractal(fields: &Definition<'_>, fragment: bool) -> Result<Spawning> {
    let skill = fields
        .entry("Skills", "PrefabKey", "Summon")
        .context("missing_summon_skill")?;
    let target = skill
        .records("Blackboard")
        .find(|r| r.str("Key") == Some("enemy_key"));
    let child = "enemy_2033_syboys";
    ensure!(
        skill.list("Blackboard").is_some_and(|rows| rows.len() == 3)
            && target.and_then(|r| r.str("ValueStr")) == Some(child)
            && fields
                .entry("TalentBlackboard", "Key", "SummonMark.enemy_key")
                .and_then(|r| r.str("ValueStr"))
                == Some(child),
        "unsupported_fractal_child"
    );
    let attack = Quota {
        threshold: skill
            .i64("SpCost")
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
            .context("invalid_summon_sp_cost")?,
        count: amount(skill_value(skill, "cnt")?)?,
        limit: amount(skill_value(skill, "limit_amount")?)?,
    };
    let (damage, lifetime) = if fragment {
        // 分形虽携带 SummonMark.enemy_key 和 cnt，预制体上没有母体的受击标记。
        (
            None,
            Some(duration(
                fields
                    .talent("Suicide.duration")
                    .context("missing_fractal_lifetime")?,
            )?),
        )
    } else {
        let quota = Quota {
            threshold: amount(
                fields
                    .talent("SummonMark.damage_counter")
                    .context("missing_fractal_damage_counter")?,
            )?,
            count: amount(
                fields
                    .talent("SummonMark.cnt")
                    .context("missing_fractal_count")?,
            )?,
            limit: amount(
                fields
                    .talent("SummonMark.limit_amount")
                    .context("missing_fractal_limit")?,
            )?,
        };
        (Some(quota), None)
    };
    Ok(Spawning::Fractal {
        child,
        attack,
        damage,
        lifetime,
    })
}

pub(super) fn parse(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
    scale: f32,
    warnings: &mut BTreeSet<String>,
) -> Result<Option<Spawning>> {
    // 仅对核过预制体与技能事件的资源版本启用。
    let Some(release) = &pkg.release else {
        return Ok(None);
    };
    if release.client_version.as_deref() != Some("2.8.01")
        || !matches!(
            release.res_version.as_deref(),
            Some(
                "26-12-16-17-03-02-23582173"
                    | "26-12-17-13-47-37-69677923"
                    | "26-12-23-16-38-06-15908684"
            )
        )
    {
        return Ok(None);
    }
    let value = |key: &str| {
        fields
            .talent(key)
            .filter(|v| *v > 0.)
            .with_context(|| format!("invalid_summon_talent:{key}"))
    };
    let mut gap = |name: &str| {
        warnings.insert(format!("enemy:{id}:{name}"));
    };
    let (rule, motion, method) = match id {
        "enemy_2047_smtree" | "enemy_10246_dcttus" | "enemy_10246_dcttus_2" => {
            ensure!(
                fields.int("Atk", -1) == 0
                    && fields.float("MoveSpeed", -1.) == 0.
                    && fields.outer_integer("LifePointReduce", -1) == 0,
                "unsupported_stationary_summon"
            );
            if id == "enemy_2047_smtree" {
                gap("tree_visibility_and_release_unverified");
                (Spawning::Tree, -1, 0)
            } else {
                (Spawning::DiscardedShell, 0, 0)
            }
        }
        "enemy_10245_dcttur" | "enemy_10245_dcttur_2" => {
            let child = if id.ends_with("_2") {
                "enemy_10246_dcttus_2"
            } else {
                "enemy_10246_dcttus"
            };
            let skill = fields
                .entry("Skills", "PrefabKey", "DropShell")
                .context("missing_drop_shell_skill")?;
            let defense = skill_value(skill, "def")?;
            let speed = skill_value(skill, "move_speed")?;
            ensure!(
                skill.list("Blackboard").is_some_and(|rows| rows.len() == 3)
                    && skill
                        .records("Blackboard")
                        .find(|r| r.str("Key") == Some("enemy_key"))
                        .and_then(|r| r.str("ValueStr"))
                        == Some(child)
                    && defense.fract() == 0.
                    && defense < 0.
                    && speed > 0.
                    && speed.is_finite(),
                "unsupported_drop_shell_override"
            );
            // dcttur_phase_check 的周期和 Change 动画长度独立于技能数值黑板。
            gap("shell_drop_phase_interruption_and_position_unverified");
            (
                Spawning::DropShell {
                    child,
                    defense_delta: defense as i32,
                    speed_delta: speed * scale,
                    check_period: duration(0.1)?,
                    duration: duration(1.)?,
                },
                0,
                1,
            )
        }
        "enemy_2023_sypult" => {
            let child = "enemy_2024_synut";
            ensure!(
                fields
                    .entry("TalentBlackboard", "Key", "Attack.enemy_key")
                    .and_then(|r| r.str("ValueStr"))
                    == Some(child),
                "unsupported_sypult_child"
            );
            gap("synut_placement_unverified");
            (Spawning::GroundHit { child }, 0, 2)
        }
        "enemy_2024_synut" => {
            ensure!(
                fields.float("MoveSpeed", -1.) == 0.,
                "unsupported_synut_movement"
            );
            // /Talent/EpDamage.synut_t 首次和后续扣血均等待 1 秒。
            let rule = Spawning::Synut {
                interval: super::FPS,
                damage: value("EpDamage.damage")?,
                erosion_ratio: value("EpDamage.attack@ep_damage_ratio")?,
            };
            (rule, 0, 1)
        }
        "enemy_2031_syboy" | "enemy_2032_syboy2" | "enemy_2033_syboys" => {
            let fragment = id == "enemy_2033_syboys";
            let rule = fractal(fields, fragment)?;
            gap("fractal_limit_scope_unverified");
            gap("fractal_route_unverified");
            if fragment {
                gap("fractal_hp_inheritance_unverified");
            }
            (rule, 0, 1)
        }
        "enemy_1141_merbow"
        | "enemy_1141_merbow_2"
        | "enemy_1144_merlgd"
        | "enemy_1144_merlgd_2" => {
            // /Skills 或 /CommonAbilities 的 AirSupportAtk/Def._enemyKey 绑定，
            // SourceSelector 仅选携带 trap_airsup_base 的机库。
            let (child, shield) = if id.ends_with("_2") {
                ("enemy_1145_atkspd_2", "enemy_1146_defspd_2")
            } else {
                ("enemy_1145_atkspd", "enemy_1146_defspd")
            };
            let archer = id.starts_with("enemy_1141_");
            let rule = if archer {
                let skill = fields
                    .entry("Skills", "PrefabKey", "AirSupportAtk")
                    .context("missing_air_support_skill")?;
                Spawning::Hangar {
                    child,
                    cast: Some(duration(skill_value(skill, "duration")?)?),
                    defense: None,
                    hp_ratio: None,
                    move_speed: None,
                }
            } else {
                let hp_ratio = value("HalfHPCallDef.hp_ratio")?;
                ensure!(hp_ratio < 1., "invalid_air_support_hp_ratio");
                Spawning::Hangar {
                    child,
                    cast: None,
                    defense: Some(shield),
                    hp_ratio: Some(hp_ratio),
                    move_speed: Some(value("AirSupSpeedUp.move_speed")?),
                }
            };
            gap("hangar_selection_and_destination_unverified");
            (rule, 0, if archer { 2 } else { 1 })
        }
        "enemy_1145_atkspd"
        | "enemy_1145_atkspd_2"
        | "enemy_1146_defspd"
        | "enemy_1146_defspd_2" => {
            let attack = id.starts_with("enemy_1145_");
            let rule = Spawning::Drone {
                lifetime: duration(value("SelfDestruction.duration")?)?,
                defense_down: attack.then(|| value("DefDown.def")).transpose()?,
                duration: attack
                    .then(|| duration(value("DefDown.duration")?))
                    .transpose()?,
                defense_bonus: (!attack)
                    .then(|| value("DefAndHpRecoveryUp.def"))
                    .transpose()?,
                regen: (!attack)
                    .then(|| value("DefAndHpRecoveryUp.hp_recovery_per_sec"))
                    .transpose()?,
            };
            gap("air_support_arrival_unverified");
            (rule, 1, if attack { 2 } else { 0 })
        }
        _ => return Ok(None),
    };
    ensure!(
        fields.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(id)
            && fields.outer_integer("Motion", -1) == motion
            && fields.outer_integer("ApplyWay", -1) == method,
        "unsupported_summon_override"
    );
    Ok(Some(rule))
}
